//! rscel-cli 集成测试：check / build / parse 子命令。
//!
//! `build` 用例会真实调用 `rustc` 并**执行生成的可执行文件**，因此默认参与
//! `cargo test --workspace`（与 `rscel-gen` 的端到端测试一致，没有任何被跳过的用例）。

use rscel_cli::{run, run_build_with, BuildMode};
use std::path::PathBuf;

/// `build` 一个样例并**收走**诊断文本（`run` 那条路走真实 stderr，集成测试拿不到）。
fn build_with_sink(src: &str, name: &str) -> (i32, String) {
    let file = write_tmp(&format!("{name}.rscel"), src);
    let out = write_tmp(&format!("{name}.exe"), "");
    let mut buf = String::new();
    let code = run_build_with(&file, &out, BuildMode::Release, &mut |line| {
        buf.push_str(line);
        buf.push('\n');
    });
    (code, buf)
}

/// 本测试进程的临时根：**每个进程一个目录**（原来固定叫 `rscel-cli-tests`）。
///
/// 为什么必须是 per-process（2026-10-12 全量门禁第 4 遍实测抓到一条红，机制另有探针量过）：
/// ① 同一个 target 里 `cargo test` 是**多线程并行**跑的，而 `valid.rscel` 被两条测试
///    （`check_valid_file_exits_zero` 与 `build_missing_o_flag_exits_3`）写到同一个路径；
///    `std::fs::write` 内部是 `File::create`（先 truncate 再写），所以一侧正读的时候
///    另一侧可以把它读成 **0 字节** → `check` 报 `RSC-E020 缺少程序入口`、退出码 1，
///    红的是那条测试的 `assert_eq!(code, 0)`。探针实测（两个线程写同一份 77 字节、
///    第三个线程读 200,000 次）：**长度不符 ≈1%，其中几乎全是 0 字节**（48297/48295、
///    49066/49066、47519/47518 三跑）⇒ 窗口是常态，不是巧合。
/// ② 同一时刻可能有**另一个批次**在跑同一个测试二进制（本文件「环境坑」的并发批次那条），
///    带上 pid 之后两边各写各的目录，这一格也一起关掉。
/// 只在 `write_tmp` 一处收口：所有产物路径都从它或 `tmp_dir()` 走，没有第二个拼法。
fn tmp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rscel-cli-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_tmp(name: &str, src: &str) -> PathBuf {
    let dir = tmp_dir();
    let path = dir.join(name);
    std::fs::write(&path, src).unwrap();
    path
}

const VALID_SRC: &str = r#"
cell main;
receive();
jump a go with();

cell a;
receive();
exit go with();
"#;

/// 端到端样例：`out(...)` 打印出被跳转到下游 Cell 的实参值。
const OUT_SRC: &str = r#"
cell main;
receive();
jump a go with(6 -> x);

cell a;
receive(x);
out("rscel-out=", x);
exit go with();
"#;

#[test]
fn parse_help_exits_zero() {
    assert_eq!(run(&["rscel".to_string(), "--help".to_string()]), 0);
}

#[test]
fn parse_version_exits_zero() {
    assert_eq!(run(&["rscel".to_string(), "--version".to_string()]), 0);
}

#[test]
fn parse_unknown_subcommand_exits_3() {
    // 未知子命令 = 参数错误 ⇒ 退 **3**（`RSupercell开发说明.md` §4.2「3 参数/IO 错误」）。
    // 这里曾经是 2，与 rustc 编译错误同码；2026-10-16 批次按规格改回 3（`docs/05` P2-⑱(d)）。
    assert_eq!(run(&["rscel".to_string(), "frobnicate".to_string()]), 3);
}

#[test]
fn check_missing_file_exits_3() {
    // 不存在的文件 → IO 错误，退出 3
    let code = run(&[
        "rscel".to_string(),
        "check".to_string(),
        tmp_dir()
            .join("does-not-exist.rscel")
            .to_string_lossy()
            .into_owned(),
    ]);
    assert_eq!(code, 3);
}

#[test]
fn check_valid_file_exits_zero() {
    let file = write_tmp("valid.rscel", VALID_SRC);
    let code = run(&[
        "rscel".to_string(),
        "check".to_string(),
        file.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 0);
}

#[test]
fn build_missing_o_flag_exits_3() {
    // 名字与 `check_valid_file_exits_zero` 那份**必须不同**：同一 target 里测试是多线程
    // 并行的，两条测试写同一个路径时，读的那一条可以正好撞上 `File::create` 的 truncate
    // 窗口 ⇒ 读到 0 字节 ⇒ E20「缺少程序入口」（2026-10-12 全量门禁实测抓到过一条这个形状的
    // 红）。唯一性由本文件末尾的 `no_two_tests_write_the_same_temp_file_name` 钉着。
    let file = write_tmp("valid_missing_o.rscel", VALID_SRC);
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 3, "缺 `-o` 是参数错误 ⇒ §4.2 的 3，不是 rustc 那一档的 2");
}

/// 参数错误这一族**整体**退 3（`RSupercell开发说明.md` §4.2），一条测试扫全族，
/// 防止以后再出现「某一格偷偷落回 2」——那正是 `docs/05` P2-⑱(d) 照出来的形状。
/// 全部用 `parse` 就会拒的形状：还没读文件就返回，所以不需要真实存在的 `.rscel`。
#[test]
fn every_argument_error_exits_3() {
    let cases: &[&[&str]] = &[
        &["trace", "nope.rscel", "--max-items", "abc"],
        &["trace", "nope.rscel", "--max-items"],
        &["trace", "nope.rscel", "--arg"],
        &["trace"],
        &["build", "nope.rscel"],
        &["check"],
        &["graph", "--mermaid", "--mermaid"],
        &["trace", "nope.rscel", "-o", "app"],
    ];
    for case in cases {
        let mut args = vec!["rscel".to_string()];
        args.extend(case.iter().map(|s| s.to_string()));
        assert_eq!(run(&args), 3, "`rscel {}` 是参数错误，该退 3", case.join(" "));
    }
}

#[test]
fn build_end_to_end_outputs_executable() {
    let file = write_tmp("build_target.rscel", VALID_SRC);
    let out = tmp_dir().join("build_target.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(code, 0, "build 应该返回 0");
    assert!(std::path::Path::new(&out).exists(), "应该生成可执行文件");
}

/// 2026-10-13 健壮性打靶渗出的崩溃：`extern rust{ }`（块内只有空白）这一份**合法 DSL**
/// 让 `check`/`build`/`graph`/`trace` 四个子命令在同一处 parser 代码上当场 panic
/// （`trim_range` 对整段空白的区间返回反区间 ⇒ `src[48..47]`，退出码 101）。
/// panic 发生在测试进程自己的线程里 ⇒ 下面任何一条子命令调用崩了本条都直接红。
#[test]
fn whitespace_only_extern_rust_block_survives_all_front_ends() {
    const SRC: &str = "entry main;\n\ncell main;\nreceive();\nextern rust{ }\nlet r = 1i64;\nout(r);\ndie;\n";
    let file = write_tmp("ws_block_target.rscel", SRC);
    let path = file.to_string_lossy().into_owned();
    let argv = |sub: &str| vec!["rscel".to_string(), sub.to_string(), path.clone()];
    assert_eq!(run(&argv("check")), 0, "check 不该报错更不该崩");
    assert_eq!(run(&argv("graph")), 0, "graph 不该崩");
    assert_eq!(run(&argv("trace")), 0, "trace 不该崩");

    let out = tmp_dir().join("ws_block_target.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        path,
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(code, 0, "空透传块的 build 应返回 0");
    let run_out = std::process::Command::new(&out)
        .output()
        .expect("运行空透传块的产物");
    assert!(run_out.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&run_out.stdout).to_string();
    assert!(stdout.contains('1'), "产物输出应含 1，实际 {stdout:?}");
}

/// 全链路验收：DSL 源 → rscel build → rustc → 运行 → stdout 符合预期。
#[test]
fn build_then_run_prints_expected_output() {
    let file = write_tmp("build_out_target.rscel", OUT_SRC);
    let out = tmp_dir()
        .join("build_out_target.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(code, 0, "build 应该返回 0");

    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("rscel-out=") && stdout.contains('6'),
        "stdout 应含 `rscel-out=` 与实参 6，实际 {stdout:?}"
    );
}

/// `build --debug` 必须真的能编译（§16.1）。
///
/// 历史缺陷：debug 模式给 rustc 传的是 **C/C++ 的 `-O0`**，rustc 直接
/// `error: Unrecognized option: '0'` —— 也就是说 `--debug` 这条路径
/// 从来没有跑通过，而测试只覆盖了 `--release`。rustc 的正确写法是
/// `-C opt-level=0`，并且 debug 还要带 `-g`。
#[test]
fn build_debug_mode_compiles_and_runs() {
    let file = write_tmp("debug_target.rscel", OUT_SRC);
    let out = tmp_dir()
        .join("debug_target.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--debug".to_string(),
    ]);
    assert_eq!(code, 0, "--debug 编译失败（退出码 {code}）");
    assert!(out.exists(), "--debug 应产出可执行文件");
    let run_out = std::process::Command::new(&out)
        .output()
        .expect("运行 --debug 产物");
    assert!(run_out.status.success(), "--debug 产物运行失败");
    let stdout = String::from_utf8_lossy(&run_out.stdout).to_string();
    assert!(stdout.contains("6"), "--debug 产物输出应含 6，实际: {stdout:?}");
}

/// §15.3：`--debug` 的产物把事件流打到 **stderr**，位置是 **DSL** 行号。
///
/// 这条是编辑器拓扑调试的数据通路：`rscel edit` 的 `/api/build` 会把这段 stderr 原样
/// 回传（见 `editor_test::debug_mode_build_endpoint_streams_trace_events`），
/// 前端拿 `@ 行:列` 就能高亮回 DSL 源。
///
/// 同时钉住两条只有真跑才能验的事：
/// - `out(...)` 的结果仍在 **stdout**，埋点一行都不许混进去；
/// - 带 `when` 的 jump **条件不成立时一行都不打**（否则追踪流会显示一次根本没发生的传输）。
#[test]
fn build_debug_mode_streams_trace_events_on_stderr() {
    let src = "entry start;\n\
               cell start;\n\
               receive(val: i64);\n\
               jump one when val == 1 go with(val -> n);\n\
               die;\n\
               \n\
               cell one;\n\
               receive(n: i64);\n\
               exit go with(n -> back);\n";
    let file = write_tmp("trace_debug.rscel", src);
    let out = tmp_dir().join("trace_debug.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--debug".to_string(),
    ]);
    assert_eq!(code, 0, "--debug 编译失败（退出码 {code}）");

    // 命中分支：spawn → jump（带这次 Packet 的键名）→ 被展开的 one 的 spawn/exit。
    let hit = std::process::Command::new(&out)
        .arg("1")
        .output()
        .expect("运行 --debug 产物");
    assert!(hit.status.success());
    let hit_out = String::from_utf8_lossy(&hit.stdout).to_string();
    let hit_err = String::from_utf8_lossy(&hit.stderr).to_string();
    assert!(
        !hit_out.contains("[rsc]"),
        "埋点必须走 stderr，stdout 不能被污染: {hit_out:?}"
    );
    assert!(
        hit_err.contains("[rsc] cell start spawn @ 2:1 recv=[val]"),
        "spawn 行要带 DSL 位置与入边键名，实际:\n{hit_err}"
    );
    assert!(
        hit_err.contains("[rsc] cell start jump -> one @ 4:1 send=[n]"),
        "plain jump 行要带目标与出边键名，实际:\n{hit_err}"
    );
    assert!(
        hit_err.contains("[rsc] cell one spawn @ 7:1 recv=[n]")
            && hit_err.contains("[rsc] cell one exit @ 9:1 send=[back]"),
        "`one` 只有一个 plain 调用点、已被实体展开，spawn/exit 仍要逐条出现:\n{hit_err}"
    );

    // 未命中分支：三条 jump 一行都不许出现，只留 die 那一行（位置 = DSL 第 5 行）。
    let miss = std::process::Command::new(&out)
        .arg("9")
        .output()
        .expect("运行 --debug 产物");
    let miss_err = String::from_utf8_lossy(&miss.stderr).to_string();
    assert!(
        miss_err.contains("[rsc] cell start die @ 5:1"),
        "die 行要给出 DSL 行号，实际:\n{miss_err}"
    );
    assert!(
        !miss_err.contains("jump ->"),
        "when 没命中的 jump 不该留下任何传输事件:\n{miss_err}"
    );
}

/// §15.3「release 模式全部删除」的端到端版：同一份 DSL 走 `--release`，
/// stderr 必须**空**，stdout 与 `--debug` 逐字相同。
#[test]
fn build_release_mode_streams_no_trace_events() {
    let src = "cell main;\n\
               receive();\n\
               jump a go with(6 -> x);\n\
               \n\
               cell a;\n\
               receive(x);\n\
               out(\"rscel-out=\", x);\n\
               exit go with();\n";
    let file = write_tmp("trace_release.rscel", src);
    let out = tmp_dir().join("trace_release.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(code, 0, "--release 编译失败（退出码 {code}）");
    let run_out = std::process::Command::new(&out).output().expect("运行产物");
    let stdout = String::from_utf8_lossy(&run_out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&run_out.stderr).to_string();
    assert!(stdout.contains("rscel-out=") && stdout.contains('6'), "实际 {stdout:?}");
    assert!(stderr.is_empty(), "release 产物的 stderr 必须是空的，实际: {stderr:?}");
    // 生成物文本里也不该有埋点（release 走的是 `GenOptions::trace = false`）。
    let rs = std::fs::read_to_string(out.with_extension("rs")).expect("读回生成物");
    assert!(!rs.contains("[rsc] "), "release 的 .rs 里出现了埋点");
}

/// 前端错误必须让 `build` 以 1 退出，并把诊断打到 stderr（§4.1）。
#[test]
fn build_reports_frontend_error_with_exit_1() {
    let bad = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump w go with(1 -> x) return(v -> r);

cell w;
receive(x: i64);
exit go with(x -> v);
"#;
    let file = write_tmp("bad_e046.rscel", bad);
    let out = tmp_dir()
        .join("bad_e046.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "plain jump 挂 return(...) 应被判前端错误（E046）");
}

/// 段序写错的用户路径验收（docs/05 P1-1）：`check` 只报点名那一段的 RSC-E033，
/// 不再给出误导性的 RSC-E042（"over 只能供给 1 个实参"，而用户明明写了 `read with`）；
/// `build` 必须**什么都不落盘** —— 非法 Rust 不该留给 rustc 去发现。
#[test]
fn misplaced_jump_segment_reports_e033_and_blocks_generation() {
    let src = "entry main;\n\ncell main;\nreceive();\nlet payload = \"x\".repeat(8);\n\
               let items: Vec<i64> = (1..=4i64).collect();\n\
               jump and consumer over items read with(payload) concurrent_limit = 2 group g1;\n\
               jump sync g1;\nexit go with();\n\n\
               cell consumer;\nreceive(x: i64, payload: Arc<String>);\nexit go with();\n";

    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(diag.contains("\"code\":33"), "应报 RSC-E033，实际: {diag}");
    assert!(!diag.contains("\"code\":42"), "不该再有误导的 RSC-E042，实际: {diag}");

    let file = write_tmp("misordered_jump.rscel", src);
    let out = tmp_dir().join("misordered_jump.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "段序写错应被前端拦下（退出码 1）");
    assert!(!rs.exists(), "E033 之后不得生成 .rs");
    assert!(!map.exists(), "E033 之后不得生成 .map.json");
    assert!(!out.exists(), "E033 之后不得生成可执行文件");
}

/// 冻结语义是**编译门禁**而不只是提示（docs/05 P3 档第 1 条的"必须由 E061 拦住"）：
/// `read with` 之后再 `go with` 同一个别名，`build` 必须退 1 且什么都不落盘 ——
/// gen 会把冻结的别名提升成 `Arc` 再交出去，那种生成物 rustc 照编，
/// 语义上却把一个"只读共享"的值又送走了，所以不能让它在 codegen 之后被发现。
#[test]
fn frozen_move_blocks_generation() {
    let src = "\
entry main;

cell main;
receive();
jump a go with(vec![1i64, 2i64] -> data);

cell a;
receive(data: Vec<i64>);
jump sink when false read with(data);
exit go with(data -> r);

cell sink;
receive(data: Arc<Vec<i64>>);
die;
";
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(diag.contains("\"code\":61"), "应报 RSC-E061，实际: {diag}");

    let file = write_tmp("frozen_move.rscel", src);
    let out = tmp_dir().join("frozen_move.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "冻结变量被 move 应被前端拦下（退出码 1）");
    assert!(!rs.exists(), "E061 之后不得生成 .rs");
    assert!(!map.exists(), "E061 之后不得生成 .map.json");
    assert!(!out.exists(), "E061 之后不得生成可执行文件");
}

/// `docs/05` P1-10（2026-10-13 裁定取 (a)）的用户路径验收：这份 DSL 改前是
/// `check OK: 3 cells, 0 errors` → `build` 一路走到 rustc、由 `E0063: missing field \`v\``
/// 打回来（**退出码 2**，且 `.rs` / `.map.json` 已经落盘）。现在必须在契约期停住：
/// 退出码 1（前端错误），三件产物一个都不落，那条带键的出口点名到键。
#[test]
fn conditional_plain_jump_with_keyed_exit_is_caught_before_rustc() {
    let src = "\
entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
jump side when x == 2 go with(x -> y);
exit go with(x -> v);

cell side;
receive(y: i64);
exit go with();
";
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(diag.contains("\"code\":48"), "应报 RSC-E048，实际: {diag}");
    assert!(diag.contains("交不出"), "诊断要点名交不出的是哪个键，实际: {diag}");

    let file = write_tmp("e0063_shape.rscel", src);
    let out = tmp_dir().join("e0063_shape.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "E048 是前端错误（退出码 1），不该走到 rustc 那一步的 2");
    assert!(!rs.exists(), "E048 之后不得生成 .rs");
    assert!(!map.exists(), "E048 之后不得生成 .map.json");
    assert!(!out.exists(), "E048 之后不得生成可执行文件");
}

/// `docs/05` P1-6 + P3「多目标 `jump and … over …`」（2026-10-13 裁定取 (a) 契约期拒绝）与
/// P1-16「多目标 `jump recurse`」（2026-10-16 批次自裁定，同族同口径）的**用户路径**验收：
/// 三种写法都在 check 层拦下，`build` 的退出码从 rustc 那一步前移到前端的 1，三件产物都不落。
///
/// 改前实测（2026-10-14，`target/scratch/batch-mt/`）：三格都是 `check OK: 3 cells, 0 errors`
/// 且 `build` 成功。plain 那一格（`jump a, b …`）程序只输出 `1`，`cell b` 一次都没执行；
/// `and … over …` 那一格运行输出 `x1= 17  x2= 0` —— 第二个槽位读的是不存在的那一格，
/// 交回的是**默认值**，而第二个目标真算出的 27 没人读；recurse 那一格运行输出 `r= 1`，
/// `--debug` 埋点里只有 `cell a` 的 spawn/exit。
///
/// 合法邻居不在本条断言里（`rscel-gen` 的
/// `multi_target_jump_and_spawns_every_target` 已经把「多目标不带 over」端到端跑成 `pair 0 100`，
/// `contracts_ok_test::multi_target_shapes_that_stay_legal_after_e049_and_e051` 钉住契约层零误报）。
#[test]
fn multi_target_jumps_are_caught_at_contract_time() {
    let plain_two = "\
entry main;

cell main;
receive();
jump a, b go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();

cell b;
receive(v: i64);
exit go with();
";
    let and_over = "\
entry main;

cell main;
receive(g1.W1.s, g1.W2.s) as (x1, x2);
let items = [1i64, 2i64, 3i64];
jump and w1, w2 go with(7i64 -> x) over items group g1;
jump sync g1;
exit go with();

cell w1;
receive(x: i64);
exit go with(x + 10i64 -> s);

cell w2;
receive(x: i64);
exit go with(x + 20i64 -> s);
";
    let recurse_two = "\
entry main;

cell main;
receive();
let mut r: Option<i64> = None;
jump recurse a, b return(v -> r) group g2;
jump sync g2;
exit go with();

cell a;
receive();
exit go with(1i64 -> v);

cell b;
receive();
exit go with(2i64 -> v);
";
    // 三条码互不吞并：`others` 是那一格里**不许**出现的另外两条。
    for (name, src, code, others) in [
        ("plain 多目标", plain_two, 49u16, &[51u16, 52][..]),
        ("and + over 多目标", and_over, 51, &[49, 52][..]),
        ("recurse 多目标", recurse_two, 52, &[49, 51][..]),
    ] {
        let diag = rscel_cli::api::check_json(src).to_compact();
        assert!(
            diag.contains(&format!("\"code\":{code}")),
            "{name} 应报 RSC-E{code:03}，实际: {diag}"
        );
        // 不许互吞：这一格只该有它自己那一条多目标诊断。
        for other in others {
            assert!(
                !diag.contains(&format!("\"code\":{other}")),
                "{name} 不该同时报 RSC-E{other:03}，实际: {diag}"
            );
        }
        assert!(diag.contains("目标"), "{name} 的诊断要点名目标，实际: {diag}");

        let file = write_tmp(&format!("multi_target_{code}.rscel"), src);
        let out = tmp_dir().join(format!("multi_target_{code}.exe"));
        let rs = out.with_extension("rs");
        let map = out.with_extension("map.json");
        for stale in [&out, &rs, &map] {
            let _ = std::fs::remove_file(stale);
        }
        let exit = run(&[
            "rscel".to_string(),
            "build".to_string(),
            file.to_string_lossy().into_owned(),
            "-o".to_string(),
            out.to_string_lossy().into_owned(),
        ]);
        assert_eq!(
            exit, 1,
            "{name} 是前端错误（退出码 1），不该走到 rustc 那一步的 2"
        );
        assert!(!rs.exists(), "{name} 被拒之后不得生成 .rs");
        assert!(!map.exists(), "{name} 被拒之后不得生成 .map.json");
        assert!(!out.exists(), "{name} 被拒之后不得生成可执行文件");
    }
}

/// P0-9 的用户路径验收：以 `}` 收尾的块语句后面还有语句，`build` 必须编得过、跑得对。
/// 修复前生成物少一个 `;`（rustc `expected ;, found keyword return`，退出码 2）。
#[test]
fn block_statement_then_more_stmts_builds_and_runs() {
    let src = "\
entry main;

cell main;
receive();
let mut n: usize = 0;
if true { n = 1usize; }
let m: usize = n + 1;
println!(\"m={}\", m);
exit go with();
";
    let file = write_tmp("block_boundary.rscel", src);
    let out = tmp_dir()
        .join("block_boundary.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 0, "块语句后的语句不该被吞掉分号，build 应返回 0");
    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("m=2"), "stdout 应为 m=2，实际 {stdout:?}");
}

/// RSC-W004（`jump and` 的多余实参）是**告警**：`check` 与 `build` 都不许因为它改退出码。
/// 依据是 D5/W002 那一族的既有口径——「程序照跑、只是这份数据没人接收」报而不拦，
/// 而 `docs/02` §11.4 的 move 机理解释不了这条形状，所以拦下来会误伤合法程序
/// （实参表达式可以只有副作用：`go with({println!("x"); 1i64} -> nobody)`）。
#[test]
fn extra_and_arg_warns_but_does_not_block() {
    let src = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = 7i64;
jump and w go with(cfg -> bogus) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with();
";
    let file = write_tmp("p13_extra.rscel", src);
    let check_code = run(&[
        "rscel".to_string(),
        "check".to_string(),
        file.to_string_lossy().into_owned(),
    ]);
    assert_eq!(check_code, 0, "多余实参只告警，check 必须退 0");

    let out = write_tmp("p13_extra.exe", "");
    let build_code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(build_code, 0, "同一份程序应该照常编译通过");
}

/// RSC-W004 那条 `jump and` 多余实参的样例（P1-3），两条测试共用。
const W004_SRC: &str = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = 7i64;
jump and w go with(cfg -> bogus) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with();
";

/// `build` 必须把 check 层的告警也打出来（docs/05 P2-④）。
///
/// 登记时的缺陷形状：同一份程序 `rscel check` 报 W004，而 `rscel build` 只有
/// `Generated …` + `Output: …` 两行 —— 日常路径上大多数人只跑 build，于是
/// W001（不可达 Cell）/W002（over 取前 N）/W004（多余实参）在最常用的入口整条消失。
/// 这条钉三件事：告警行确实出现、计数行与 `check` 逐字同形、告警仍然不阻断构建。
#[test]
fn build_sinks_check_warnings() {
    let (code, stderr) = build_with_sink(W004_SRC, "p24_warn");
    assert_eq!(code, 0, "告警不阻断构建，stderr:\n{stderr}");
    assert!(stderr.contains("不在任何目标的 receive 键里"), "告警正文要在 build 输出里，实际:\n{stderr}");
    // 计数行与 `run_check` 同一份格式串（`check_report` / `check_count_line`）。
    assert!(stderr.contains("check: 2 cells, 0 errors, 1 warnings"), "计数行要同形，实际:\n{stderr}");
    // 位数（docs/05 P1-11，2026-10-13 裁定取 (a)）：`build` 这一路与 `check` 用同一份
    // 渲染器，所以打出来的也必须是三位 `RSC-W004`，不是改前的 `RSC-W4`。
    assert!(stderr.contains("RSC-W004: "), "告警码必须补零到三位，实际:\n{stderr}");
    // 顺序：告警属于 check 阶段，必须在 gen 那行之前说完（与 check 的叙事一致）。
    let warn_at = stderr.find("RSC-W").unwrap();
    let gen_at = stderr.find("Generated ").unwrap();
    assert!(warn_at < gen_at, "check 告警应排在 Generated 之前，实际:\n{stderr}");
}

/// 干净程序的 build 输出**一行都不许多**：P2-④ 补的是「有告警时的那几行」，
/// 不是每次构建都多打一段 check 摘要。基准台 `scripts/bench/run.sh` 与编辑器的
/// 构建页签都读这段文本，无告警时多两行就是把信号换成了噪声。
#[test]
fn clean_build_adds_no_check_lines() {
    let src = "cell main;\nreceive();\njump a go with(6 -> x);\n\ncell a;\nreceive(x);\nout(\"v=\", x);\nexit go with();\n";
    let (code, stderr) = build_with_sink(src, "p24_clean");
    assert_eq!(code, 0, "样例本身该编得过，stderr:\n{stderr}");
    assert!(!stderr.contains("check"), "无诊断时不该出 check 行，实际:\n{stderr}");
    assert!(stderr.contains("Generated ") && stderr.contains("Output: "), "两行既有输出要在，实际:\n{stderr}");
}

/// P1-5：入口 Cell 的 argv 承载告警（`RSC-W003`）在两个入口都要出，且都不阻断。
///
/// 登记时的缺陷形状：`rscel check` 对承载不了的键**零诊断**，生成物把命令行实参整条丢掉
/// （`cell_main(Default::default())`），用户只有跑起来看见 `carried=0` 才发现。
/// 这条钉三件事：告警文本真出现在 `check` 与 `build` 两个入口、退出码仍是 0、
/// 而**生成物的运行期语义没改**（仍然 `Default::default()`，那一半等维护者裁定）。
const W003_SRC: &str = "entry main;\n\ncell main;\nreceive(nums: Vec<i64>);\nlet s = nums.len();\nprintln!(\"carried={}\", s);\nexit go with();\n";

#[test]
fn check_warns_on_uncarryable_entry_key() {
    let file = write_tmp("p15_argv.rscel", W003_SRC);
    let path = file.to_string_lossy().into_owned();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rscel"))
        .args(["check", &path])
        .output()
        .expect("跑 rscel check");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "W003 是告警，`check` 仍退 0，stderr:\n{stderr}");
    assert!(stderr.contains("RSC-W"), "要有 W 级诊断码，实际:\n{stderr}");
    assert!(stderr.contains("承载不了"), "要点名承载不了这一半，实际:\n{stderr}");
    assert!(stderr.contains("`nums`"), "要点名键，实际:\n{stderr}");
    assert!(stderr.contains("check: 1 cells, 0 errors, 1 warnings"), "计数行要同形，实际:\n{stderr}");
}

#[test]
fn build_warns_on_uncarryable_entry_key_but_keeps_the_same_codegen() {
    let (code, stderr) = build_with_sink(W003_SRC, "p15_build");
    assert_eq!(code, 0, "告警不阻断构建，stderr:\n{stderr}");
    assert!(stderr.contains("承载不了"), "告警正文要在 build 输出里，实际:\n{stderr}");
    assert!(stderr.contains("check: 1 cells, 0 errors, 1 warnings"), "计数行与 `check` 同形，实际:\n{stderr}");
    // 运行期那一半本轮刻意不动：承载不了仍然落 Default，实参仍然被丢弃。
    let rs = std::fs::read_to_string(tmp_dir().join("p15_build.rs")).expect("读回生成物");
    assert!(rs.contains("let _ = cell_main(Default::default());"), "生成物形状不变，实际:\n{rs}");
}

/// RSC-W060（小 POD 上显式 `force read with`）那一格的样例（`docs/05` P3-6，2026-10-13 裁定取 (a)）。
///
/// 接收端标成 `Arc<i64>` 是刻意的：这一格**改前改后都必须编得过**（`build` 退 0）。
/// 若写成无注解的 `receive(n)`，rustc 会因 gen 把 `x` 提升成 `Arc<i64>` 报 E0308 ——
/// 那是另一条已登记的形状（`frozen_move_test` 里带兜底的那条），不该混进这条用例。
const W060_SRC: &str = "\
entry main;

cell main;
receive();
jump a go with(7i64 -> x);

cell a;
receive(x: i64);
jump b force read with(x -> n);

cell b;
receive(n: Arc<i64>);
die;
";

/// `rscel check` 现在要按 `docs/02` §8.3 那句兑现 RSC-W060，但**不因此阻断**。
#[test]
fn check_warns_on_force_read_with_on_small_pod() {
    let file = write_tmp("p36_w060.rscel", W060_SRC);
    let path = file.to_string_lossy().into_owned();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rscel"))
        .args(["check", &path])
        .output()
        .expect("跑 rscel check");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "W060 是告警，`check` 仍须退 0，stderr:\n{stderr}");
    assert!(stderr.contains("RSC-W060: "), "码要补零到三位且确实是 W 级，实际:\n{stderr}");
    assert!(stderr.contains("`x: i64`"), "要点名用户写的那个别名与它的声明类型，实际:\n{stderr}");
    assert!(stderr.contains("force read with"), "要点名触发它的那段语法，实际:\n{stderr}");
    assert!(stderr.contains("check: 3 cells, 0 errors, 1 warnings"), "计数行要与既有告警同形，实际:\n{stderr}");
}

/// 同一条告警在 `build` 这一路也要打出来（P2-④ 那条口径：日常路径大多数人只跑 build），
/// 并且**不改生成物**：W060 只多一行 stderr，`x` 照样提升成 `Arc<i64>`。
#[test]
fn build_warns_on_force_read_with_without_changing_codegen() {
    let (code, stderr) = build_with_sink(W060_SRC, "p36_w060_build");
    assert_eq!(code, 0, "告警不阻断构建，stderr:\n{stderr}");
    assert!(stderr.contains("RSC-W060: "), "告警行要在 build 输出里，实际:\n{stderr}");
    assert!(stderr.contains("check: 3 cells, 0 errors, 1 warnings"), "计数行与 `check` 同形，实际:\n{stderr}");
    let warn_at = stderr.find("RSC-W060").unwrap();
    let gen_at = stderr.find("Generated ").unwrap();
    assert!(warn_at < gen_at, "check 告警应排在 Generated 之前，实际:\n{stderr}");
    let rs = std::fs::read_to_string(tmp_dir().join("p36_w060_build.rs")).expect("读回生成物");
    assert!(rs.contains("Arc<i64>"), "生成物的 Arc 提升那一半不许因为改告警而动，实际:\n{rs}");
}

/// 同一条 check 层诊断在四个子命令里必须是**同一串文本**（docs/05 P2-⑤）。
///
/// 这条真起进程比字符串，因为被比的是四个用户入口的 stdout/stderr 本身：
/// 改前 `check`/`build` 走 `check_report`，而 `graph`/`trace` 共用一个
/// `graph::print_diagnostics`，两族诊断都走 parser 的 `Diagnostic::render` ——
/// 于是同一个 W004 在 `rscel check` 里是 `RSC-W4: …`、在 `rscel graph`/`rscel trace`
/// 里是 `RSC-W004: …`（**同一个码两种位数**），而 `graph` stdout 的「风险点」那一行
/// 还额外丢掉 `detail` 与行列（实测只有 `位置: main`）。
///
/// 这里比的是「跨子命令不许不同」；位数本身另由
/// [`terminal_diagnostic_codes_are_padded_and_searchable`] 钉死（P1-11 已裁定取 (a)：
/// 统一补零到三位，2026-10-15 落地）。两条合起来才封住「同一个码两种字符串」。
#[test]
fn check_diagnostic_text_is_identical_across_subcommands() {
    let file = write_tmp("p25_width.rscel", W004_SRC);
    let path = file.to_string_lossy().into_owned();
    let bin = env!("CARGO_BIN_EXE_rscel");

    // stderr 上只取诊断行（计数行 `check: …` 是 check 独有的收尾，不参与比较）。
    let diag_lines = |args: &[&str]| -> Vec<String> {
        let out = std::process::Command::new(bin)
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("跑 {bin} {args:?} 失败: {e}"));
        String::from_utf8_lossy(&out.stderr)
            .lines()
            .filter(|l| l.starts_with("RSC-"))
            .map(str::to_string)
            .collect()
    };

    let check = diag_lines(&["check", &path]);
    assert_eq!(check.len(), 1, "样例应恰好发一条诊断，实际: {check:?}");
    assert_eq!(diag_lines(&["graph", &path]), check, "graph 的 stderr 诊断行必须与 check 逐字相同");
    assert_eq!(diag_lines(&["trace", &path]), check, "trace 的 stderr 诊断行必须与 check 逐字相同");

    // 同一次 `rscel graph` 里：stdout 的「风险点」那一行（去掉两空格缩进）也得是同一串。
    let graph = std::process::Command::new(bin)
        .args(["graph", &path])
        .output()
        .expect("跑 rscel graph");
    let risk: Vec<String> = String::from_utf8_lossy(&graph.stdout)
        .lines()
        .filter(|l| l.starts_with("  RSC-"))
        .map(|l| l.trim_start_matches("  ").to_string())
        .collect();
    assert_eq!(risk, check, "同一次 graph 里 stdout 的风险点行与 stderr 的诊断行必须逐字相同");
    // 那两条被手抄格式丢掉的信息现在必须回来（缺任意一条就是又抄了一遍）。
    assert!(check[0].contains("目标可接收的键"), "detail 不许丢: {:?}", check[0]);
    assert!(check[0].contains("位置: cell main @ "), "行列不许丢: {:?}", check[0]);
}
/// 八份夹具的源码：每份**只**为了发一个目标码，形状取自 `docs/05` P1-11 的实测表
/// 与 `rscel-check/tests/contracts_err_test.rs`（同一份源在两个入口各跑一次没有意义，
/// 位数是渲染层的事，跑一次 `check` 就够）。
const P111_DUP_SRC: &str = "cell a;\nreceive();\ndie;\ncell a;\nreceive();\ndie;\n";
const P111_ALIAS_SRC: &str = r#"
cell main;
receive();
let mut r: i64 = 0i64;
jump recurse w go with(1i64 -> x) return(v -> r) group g;
jump sync g;
exit go with();

cell w;
receive(x: i64);
exit go with(x -> v);
"#;
const P111_READ_ARC_SRC: &str = r#"
cell main;
receive(data: String);
jump w read with(data);

cell w;
receive(data: String);
exit go with();
"#;
const P111_DEADCODE_SRC: &str = "cell main;\nreceive();\nexit go with();\nlet x: i64 = 1i64;\n";
const P111_E048_SRC: &str = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
jump side when x == 2 go with(x -> y);
exit go with(x -> v);

cell side;
receive(y: i64);
exit go with();
"#;
const P111_E049_SRC: &str = r#"
cell main;
receive();
jump a, b go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();

cell b;
receive(v: i64);
exit go with();
"#;
const P111_E051_SRC: &str = r#"
cell main;
receive(g1.W1.s, g1.W2.s) as (x1, x2);
let items = [1i64, 2i64, 3i64];
jump and w1, w2 go with(7i64 -> x) over items group g1;
jump sync g1;
exit go with();

cell w1;
receive(x: i64);
exit go with(x + 10i64 -> s);

cell w2;
receive(x: i64);
exit go with(x + 20i64 -> s);
"#;
// `docs/05` P1-16（2026-10-16 落地 RSC-E052）：recurse 多目标，与上面两格同族。
const P116_E052_SRC: &str = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump recurse a, b return(v -> r) group g2;
jump sync g2;
exit go with();

cell a;
receive();
exit go with(1i64 -> v);

cell b;
receive();
exit go with(2i64 -> v);
"#;

/// `docs/05` P1-21（2026-10-16）：块里 `jump sync` 解包出的别名被块外读到。
const P121_E053_SRC: &str = r#"
entry main;

cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64, 3i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
out("A=", a);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;

/// 跑一次 `rscel check`，收 stderr 上的诊断行（计数行 `check: …` 不是诊断，不参与）。
fn check_diag_lines_of(name: &str, src: &str) -> Vec<String> {
    let file = write_tmp(name, src);
    let path = file.to_string_lossy().into_owned();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rscel"))
        .args(["check", &path])
        .output()
        .unwrap_or_else(|e| panic!("跑 rscel check {name} 失败: {e}"));
    let lines: Vec<String> = String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter(|l| l.starts_with("RSC-"))
        .map(str::to_string)
        .collect();
    assert!(!lines.is_empty(), "{name} 一份诊断都没发，夹具的形状大概已经失效");
    lines
}

/// 从一行 `RSC-E010: …` 取出码串本身（第一个 `:` 之前的那一段）。
fn code_token_of(line: &str) -> &str {
    line.split(':').next().unwrap_or(line)
}

/// 终端上的码串必须**补零到三位**，而且那一串必须能在 `docs/02` §15.2 的码表里原样搜到
/// （`docs/05` P1-11，2026-10-13 裁定取 (a)，2026-10-15 落地）。
///
/// 为什么第二条也进断言：这条缺陷的用户可见后果不是"位数不好看"，而是**文档检索断了**。
/// 改前实测（HEAD 二进制 `target/p111-before/debug/rscel.exe`，逐字读数在
/// `target/scratch/batch-p111/before-check.txt`）：check 族每一条都少零 ——
/// `RSC-E36` / `RSC-E37` / `RSC-E10` / `RSC-W4` / `RSC-E48` / `RSC-E49` / `RSC-E51`，
/// 而 §15.2 全表按三位登记 ⇒ 用户从终端复制那一串去搜文档，一条都搜不到。
/// 只断言"是三位"在未来出现四位码值时会变成空规则；断言"终端串 = 码表键"钉的才是
/// 用户实际依赖的那个契约。
///
/// 两份 `RSC-E036` 夹具（parser 的 cell 名重复 / check 的 recurse 别名）是**码值层撞号**，
/// 裁定 (b) 重编号本轮不做，集合由 `rscel-check/tests/code_registry_test.rs` 钉住。
/// 第 10 格是 `RSC-W060`：它 2026-10-15 之前没有发出点（`docs/05` P3-6），所以进不了这张表 ——
/// 一条永远不打印的码没法断言"终端上那一串能搜到"。夹具是 `W060_SRC`（定义在本文件靠前的
/// P3-6 那一节，与 `check_warns_on_force_read_with_on_small_pod` 共用同一份源）。
/// 要记下的副作用是：改前两支分别渲染成 `RSC-E036` 与 `RSC-E36`，撞号在字符串层看不见；
/// 位数统一之后两支都是 `RSC-E036`，**撞号第一次变成用户可见**，区分只剩消息正文与
/// §15.2 里那两行各自的「层」列。所以裁定 (a) 并没有让撞号消失，只是把它从"检索断链"
/// 换成了"同号两条规则"——(b) 落地那天这两行的 `want` 要跟着改。
#[test]
fn terminal_diagnostic_codes_are_padded_and_searchable() {
    // 文件名写成字面量挂在调用点上，让 `no_two_tests_write_the_same_temp_file_name`
    // 那条源码审计能扫到（名字藏在元组里它就看不见，这条测试的临时文件也就没人复核）。
    let cases: [(Vec<String>, &str); 13] = [
        (check_diag_lines_of("p111_dup.rscel", P111_DUP_SRC), "RSC-E036"),
        (check_diag_lines_of("p111_alias.rscel", P111_ALIAS_SRC), "RSC-E036"),
        (check_diag_lines_of("p111_read_arc.rscel", P111_READ_ARC_SRC), "RSC-E037"),
        (check_diag_lines_of("p111_deadcode.rscel", P111_DEADCODE_SRC), "RSC-E010"),
        (check_diag_lines_of("p111_w004.rscel", W004_SRC), "RSC-W004"),
        (check_diag_lines_of("p111_e048.rscel", P111_E048_SRC), "RSC-E048"),
        (check_diag_lines_of("p111_e049.rscel", P111_E049_SRC), "RSC-E049"),
        (check_diag_lines_of("p111_e051.rscel", P111_E051_SRC), "RSC-E051"),
        // E052 自 2026-10-16 才有发出点（`docs/05` P1-16 批次自裁定取 (a)）。
        (check_diag_lines_of("p116_e052.rscel", P116_E052_SRC), "RSC-E052"),
        // E053 自 2026-10-16 才有发出点（`docs/05` P1-21 的引用侧作用域判据）。
        (check_diag_lines_of("p121_e053.rscel", P121_E053_SRC), "RSC-E053"),
        // E054 自 2026-10-18 才有发出点（`docs/05` P1-28 的 D2 入边类型冲突）。这一格同时钉住
        // "发出方在 cli 的新码也照样进 §15.2 那张表"——登记处与发出方分家之后，检索断链的风险
        // 比 check 族更高，所以这张表对它一视同仁。
        (check_diag_lines_of("p128_e054.rscel", E054_SRC), "RSC-E054"),
        // E055 自 2026-10-19 才有发出点（`docs/05` P1-37 的同 Cell 键集一致性）。夹具发**两条**
        // 同码诊断（两条出口各一条），这张表按行遍历，所以两条都得是补零三位 —— 少补一个零也咬得住。
        (check_diag_lines_of("p137_e055_searchable.rscel", E055_SRC), "RSC-E055"),
        // W060 自 2026-10-15 才有发出点（`docs/05` P3-6 裁定取 (a)），所以它今天才进这张表。
        (check_diag_lines_of("p111_w060.rscel", W060_SRC), "RSC-W060"),
    ];
    let docs = include_str!("../../../docs/02-Rscel语言规范.md");

    for (lines, want) in cases {
        for line in &lines {
            let token = code_token_of(line);
            let mut chars = token.chars();
            let head: String = chars.by_ref().take(4).collect();
            let letter = chars.next();
            let digits: String = chars.collect();
            assert_eq!(head, "RSC-", "码串的形状不是 `RSC-<字母><数字>`: {line}");
            assert!(matches!(letter, Some('E') | Some('W')), "字母只能是 E/W: {line}");
            // 全表今天的码值最大是 901（三位），所以这里可以钉死"恰好三位"；
            // 真要引入四位码值，这条会红，那是**有意**让人来这里改判据。
            assert!(digits.len() == 3 && digits.chars().all(|c| c.is_ascii_digit()),
                "码值必须补零到三位，实际 `{token}`（少零就是 P1-11 那条缺陷复活）: {line}");
        }
        assert!(
            lines.iter().any(|l| code_token_of(l) == want),
            "夹具应发出 {want}，实际 {:?}",
            lines.iter().map(|l| code_token_of(l).to_string()).collect::<Vec<_>>()
        );
        assert!(
            docs.contains(&format!("| {want} |")),
            "{want} 在 `docs/02` §15.2 的码表里搜不到 —— 用户从终端复制这一串就是白跑一趟"
        );
    }
}

// ---------------------------------------------------------------------------
// `rscel trace --arg`（2026-10-16 登记为 `docs/05` P2-⑱，含 (b) 那条批次自裁定）
//
// check 层早有 `TraceOptions.entry_args` 的单测，CLI 这一路（argv → `--arg` →
// `TraceRequest.args` → `run_trace` 里的 `entry_args`）却一份回归都没有：把
// `trace_cli.rs` 那句 `entry_args: req.args.clone()` 删掉，改前全量门禁一条不会红。
// 下面四条钉这条管子，外加两条钉具名/位置的落位判据（P2-⑱(b)：具名占它点名的槽，
// 位置值只捡空槽，所以同一串实参的结果与书写顺序无关）。
// ---------------------------------------------------------------------------

/// 入口有一个 `receive(n: i64)`，两条带 `when` 的 plain jump 分别要 `n > 1` / `n > 100`。
/// 两个阈值让「具名值落进哪个槽」「条件真的被求值过」都能在步数上看出来。
const TRACE_ARG_SRC: &str = r#"
entry main;

cell main;
receive(n: i64);
jump a when n > 1 go with(n -> v);
jump b when n > 100 go with(n -> v);
die;

cell a;
receive(v: i64);
exit go with(v -> k);

cell b;
receive(v: i64);
exit go with(v -> k);
"#;

/// 真起进程跑 `rscel trace`：`run` 那条路把干跑结果写到**真实 stdout**，
/// 集成测试里收不到，所以只能 spawn（`CARGO_BIN_EXE_rscel` 保证二进制出自当前树）。
fn trace_process(file: &std::path::Path, extra: &[&str]) -> (i32, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rscel"))
        .arg("trace")
        .arg(file)
        .args(extra)
        .output()
        .expect("跑 rscel trace");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn trace_entry_args_drive_the_simulated_branch() {
    let file = write_tmp("p_tracearg_branch.rscel", TRACE_ARG_SRC);

    // 具名：n=5 ⇒ `n > 1` 判真、`n > 100` 判假 ⇒ 链路里有 a 没有 b。
    let (code, stdout) = trace_process(&file, &["--arg", "n=5"]);
    assert_eq!(code, 0, "样例 check 零诊断，trace 该退 0，实际 stdout:\n{stdout}");
    assert!(stdout.contains("packet: v=5"), "具名实参要落进 receive 键 n 并跟着 `go with(n -> v)` 传到 a，实际:\n{stdout}");
    assert!(stdout.contains("→ a"), "n=5 该进 a，实际:\n{stdout}");
    assert!(!stdout.contains("→ b"), "n=5 时 `n > 100` 判假，b 不许出现在链路里，实际:\n{stdout}");

    // 位置：`3` 落进 0 号槽（= n），与写 `n=3` 等价。
    let (code, stdout) = trace_process(&file, &["--arg", "3"]);
    assert_eq!(code, 0, "实际 stdout:\n{stdout}");
    assert!(stdout.contains("packet: v=3"), "位置实参要按 receive 顺序落位，实际:\n{stdout}");

    // 判假的那一格：少了它，"只要给了 --arg 就无条件进分支"那种写法也能过上面两条。
    let (_, stdout) = trace_process(&file, &["--arg", "n=1"]);
    assert!(!stdout.contains("→ a") && !stdout.contains("→ b"), "n=1 两条 when 都判假，只剩 die，实际:\n{stdout}");
    assert!(stdout.contains("[die]"), "两条分支都不命中时入口该落到 die，实际:\n{stdout}");
}

#[test]
fn trace_names_the_entry_args_it_could_not_place() {
    let file = write_tmp("p_tracearg_notes.rscel", TRACE_ARG_SRC);

    // 具名但 receive 里没这个键 ⇒ 点名"已忽略"，并把仍未传值的键一起列出（不静默）。
    let (code, stdout) = trace_process(&file, &["--arg", "bogus=5"]);
    assert_eq!(code, 0, "落位失败是模拟的说明，不是错误，仍该退 0，实际 stdout:\n{stdout}");
    assert!(stdout.contains("入口参数 `bogus` 在 `main` 的 receive 里不存在，已忽略"), "实际:\n{stdout}");
    assert!(stdout.contains("入口 `main` 未传值的 receive 键：n（n）"), "实际:\n{stdout}");
    // n 没传值 ⇒ 两条 when 都**不可解释**（不是判假）。不可解释的分支仍留一条 jump 步并写明
    // "不进入目标"，判假的分支则整条不出（上面那条测试用的就是这一格），所以这里能断的
    // 是"没有任何一步发生在目标 Cell 里"。
    assert!(!stdout.contains("[exit]"), "两个目标 Cell 都不该被进入，实际:\n{stdout}");

    // 位置值多到没有槽位 ⇒ 同样点名，而已经落位的那一份照常传下去。
    let (_, stdout) = trace_process(&file, &["--arg", "5", "--arg", "x"]);
    assert!(stdout.contains("入口参数 `x` 没有对应的 receive 槽位，已忽略"), "实际:\n{stdout}");
    assert!(stdout.contains("packet: v=5"), "`5` 已占住 0 号槽，多余的 `x` 不该动它，实际:\n{stdout}");
    assert!(stdout.contains("[exit]"), "n=5 该进 a（a 里有 exit 那一步），实际:\n{stdout}");
}

/// 两槽入口：`receive(n, m)`，两条带 `when` 的 plain jump 各按一个键分支，
/// 于是「位置值落进了哪个槽」在 packet 键名上直接可读（`v=` 走 a、`w=` 走 b）。
const TRACE_ARG_TWO_SLOTS_SRC: &str = r#"
entry main;

cell main;
receive(n: i64, m: i64);
jump a when n > 1 go with(n -> v);
jump b when m > 1 go with(m -> w);
die;

cell a;
receive(v: i64);
exit go with(v -> k);

cell b;
receive(w: i64);
exit go with(w -> k);
"#;

/// P2-⑱(b) 的裁定落地：**具名值占它点名的槽，位置值只填还空着的槽**，
/// 所以同一串 `--arg` 的模拟结果与书写顺序无关（改前是位置值静默盖掉具名值）。
#[test]
fn trace_named_entry_args_keep_their_slot_while_positionals_take_free_ones() {
    let file = write_tmp("p_tracearg_slots.rscel", TRACE_ARG_TWO_SLOTS_SRC);

    // `n=5` 占住 n，位置值 `3` 只能落到还空着的 m ⇒ 走 b 那一支，而 a 拿到的是 5 不是 3。
    let (_, stdout) = trace_process(&file, &["--arg", "n=5", "--arg", "3"]);
    assert!(stdout.contains("packet: v=5"), "具名值不许被后面的位置值盖掉，实际:\n{stdout}");
    assert!(stdout.contains("packet: w=3"), "位置值要落到第一个空槽（m），实际:\n{stdout}");

    // 顺序翻转 ⇒ **逐字节相同**的读数。这一格才是这条判据真正要钉的东西：
    // 改前 `--arg 3 --arg n=5` 与 `--arg n=5 --arg 3` 给出两条不同的链路，
    // 而 dry-run 是拿来复现链路的，复现工具不该对实参手串的顺序敏感。
    let (_, reversed) = trace_process(&file, &["--arg", "3", "--arg", "n=5"]);
    assert_eq!(stdout, reversed, "同一批实参换顺序，链路必须逐字节相同");
}

/// 单槽入口上「具名赢、位置值装不下」那一格：多出来的位置值必须**点名**，不能静默。
#[test]
fn trace_positional_with_no_free_slot_is_named_not_silent() {
    let file = write_tmp("p_tracearg_order.rscel", TRACE_ARG_SRC);

    let (_, stdout) = trace_process(&file, &["--arg", "n=5", "--arg", "3"]);
    assert!(stdout.contains("packet: v=5"), "n 已被具名值占住，位置值不该动它，实际:\n{stdout}");
    assert!(
        stdout.contains("入口参数 `3` 没有对应的 receive 槽位，已忽略"),
        "落不进槽位的位置值要进末尾「说明」，实际:\n{stdout}"
    );

    let (_, reversed) = trace_process(&file, &["--arg", "3", "--arg", "n=5"]);
    assert_eq!(stdout, reversed, "单槽上换顺序也必须逐字节相同（改前这一格是 3 与 5 两条不同链路）");
}

/// 收集 `marker` 之后紧跟的那一个双引号字面量（只服务于下面那条源码审计，不解析 Rust）。
fn literals_after(text: &str, marker: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(marker) {
        rest = &rest[i + marker.len()..];
        if let Some(stripped) = rest.trim_start().strip_prefix('"') {
            if let Some(end) = stripped.find('"') {
                out.push(stripped[..end].to_string());
            }
        }
    }
    out
}

/// **源码层面的不变式**：同一个测试进程里，两条测试不许写同一个临时文件名。
///
/// 为什么不写成"跑很多遍看会不会红"：那个窗口实测约 1% 的读会撞上（两个写者、20 万次读，
/// 长度不符 47,519–49,066 次，其中几乎全是 0 字节），而"随机红"恰恰是它最不容易被规律抓住的形状
/// —— 成因是 `std::fs::write` 内部 `File::create` 先 truncate 再写，所以只要有两个同名写点，
/// 读侧就有一个可见的 0 字节窗口。把它钉成**结构约束**比赌调度便宜。
///
/// 本文件的临时根已经带上 pid（见 `tmp_dir`），这一条把"同一个进程内两个测试同名"也关掉：
/// 2026-10-12 全量门禁第 4 遍抓到的一条红就是这个形状（`valid.rscel` 被两条测试写，
/// 红的是 `check_valid_file_exits_zero` 的 `assert_eq!(code, 0)`，实际拿到 1 +
/// `RSC-E20: 缺少程序入口 … 0 cells`）。
#[test]
fn no_two_tests_write_the_same_temp_file_name() {
    let text = include_str!("cli_smoke.rs");
    // 审计代码自己当然含有 `write_tmp(` 这类 marker 文本，扫到就会把 marker 字面量后面的东西
    // 当成文件名 ⇒ 扫描范围在审计代码开始之前切断。
    let scanned = text.split("fn literals_after(").next().unwrap_or(text);
    let mut names = literals_after(scanned, "write_tmp(");
    // `check_diag_lines_of` 自己把名字转手给 `write_tmp(`，所以调用点上的字面量要单独扫一次
    // （不扫的话 P1-11 那八份夹具对这条审计就是隐形的，同名冲突也就没人管了）。
    names.extend(literals_after(scanned, "check_diag_lines_of("));
    names.extend(literals_after(scanned, ".join("));
    names.sort();
    let mut dup: Vec<&str> = Vec::new();
    for pair in names.windows(2) {
        if pair[0] == pair[1] {
            dup.push(pair[0].as_str());
        }
    }
    dup.dedup();
    assert!(dup.is_empty(), "这些临时文件名被两条以上的测试写（并发下读侧能撞见 0 字节）：{dup:?}");
    // 至少扫到了一批名字 —— 一个都没扫到说明 marker 形状变了，那这条审计就形同虚设。
    assert!(names.len() >= 10, "只扫到 {} 个名字，审计的匹配形状大概已经失效", names.len());
}

/// P1-18 的另一半（gen 侧）在**用户路径**上的验收：块里创建的 group、块里那条 `jump sync`
/// 必须真的等到子实例。改前（2026-10-15 实测 `target/scratch/batch-p118/n9_…`）：
/// `build` 退 **0**、程序打出 `done` 就退出，三个子实例**一个都没跑**（trace 只有
/// `group g1 derive`、没有 `group g1 done`），因为生成物把那条 sync 换成了一行注释。
/// 断言不用逐字整串：并行组的打印顺序不由语言规定，所以这里断的是
/// **「父侧那句打印必须排在全部子实例之后」**——这正是 `jump sync` 唯一承诺的事。
#[test]
fn block_scoped_group_sync_waits_for_every_child() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let items: Vec<i64> = vec![1i64, 2i64, 3i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 1 group g1; jump sync g1; }\n\
out(99i64);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
out(x);\n\
exit go with(x -> A);\n\
";
    let file = write_tmp("block_group_sync.rscel", src);
    let out = tmp_dir().join("block_group_sync.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--debug".to_string(),
    ]);
    assert_eq!(code, 0, "块里的创建者 + 块里的 sync 应该编得过（退出码 {code}）");
    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let mut lines: Vec<String> = stdout
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let last = lines.pop().unwrap_or_default();
    assert_eq!(
        last, "99",
        "`out(99i64)` 排在 `jump sync g1` 之后，它必须是最后一行；不是就说明没等到子实例，实际 {stdout:?}"
    );
    lines.sort();
    assert_eq!(
        lines,
        vec!["1".to_string(), "2".to_string(), "3".to_string()],
        "三个子实例都要在 sync 之前跑完（改前这一格是空表），实际 {stdout:?}"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-20 的用户路径（2026-10-16 批次自裁定：§3.5.2 块语句**就是** group 与
// 多包 receive 别名的绑定作用域）。
//
// 改前实测（样例 `target/scratch/batch-p120/`，HEAD 臂二进制 `0f7fd385e4…`）：
//   · 创建者 / sync / 别名读三条都在块里 → `RSC-E044: 包名 \`g1.W1\` 不是本 Cell 任何 group
//     的合法槽位 … 本 Cell 创建的 group = []`、`check: 2 cells, 1 errors` 退 **1**，
//     `build` 随之退 **1**、三件产物一个不落；
//   · 创建者在块里、`jump sync` 在顶层 → 也退 **1**，但消息说的是"未在本 Cell 创建"，
//     而本 Cell 明明创建了它（真实理由是句柄活在那一层块里）。
// 同一形状把三条都写在顶层（`p20_toplevel_alias.rscel`）改前改后都是 `check OK` + `A= 2`
// ⇒ 差的从来只是那两处扫描的覆盖面，不是语义。
// ---------------------------------------------------------------------------

/// 块里创建的组、块里 sync、块里读那个**没有类型注解**的多包别名 ⇒ 全链路编得过、
/// 跑出 `A= 2`（与顶层对照同值）。这一格走的是真实 `rscel build`：check 的 E044 形状校验、
/// gen 的 D2 类型传播、rustc 三段都得对上，任何一侧没跟上都拿不到产物。
#[test]
fn block_scoped_multi_pkg_alias_builds_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64, 3i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out(\"A=\", a); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let file = write_tmp("block_multi_pkg_alias.rscel", src);
    let out = tmp_dir().join("block_multi_pkg_alias.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(code, 0, "块里的组 + 块里的 sync + 块里的别名读应该编得过（退出码 {code}）");
    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        stdout.contains("A=") && stdout.contains('2'),
        "`W1` 槽位取回的是第一个子实例的 `A`（1+1=2），实际 {stdout:?}"
    );
}

/// §6.5 承诺的**点号读法**（不写 `as`，直接 `out("A=", g1.W1.A)`）走真实 `rscel build` 全链路。
///
/// `docs/05` P1-22 的复现格：改前 `check OK` 退 **0** 而 `build` 退 **2**（rustc
/// `E0425: cannot find value \`g1\``），因为 gen 的 `rewrite` 只把末段 `A` 换成 `v_a`、
/// 把 `g1.W1.` 前缀原样留在 Rust 里。P1-20 条目原文那条复现命令用的就是这个写法 ⇒ 那条
/// 样例从今天起才真能编得过。
#[test]
fn toplevel_dotted_multi_pkg_read_builds_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A);\n\
let items: Vec<i64> = (1..=3i64).collect();\n\
jump and w over items concurrent_limit = 2 group g1;\n\
jump sync g1;\n\
out(\"A=\", g1.W1.A);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let file = write_tmp("toplevel_dotted_read.rscel", src);
    let out = tmp_dir().join("toplevel_dotted_read.exe");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
        "--release".to_string(),
    ]);
    assert_eq!(code, 0, "点号读法应该编得过（退出码 {code}）");
    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert_eq!(
        stdout.trim(),
        "A= 2",
        "点号读法必须与 `as` 别名读法交出同一个槽位的同一个值"
    );
}

/// **反面闸门**：点号读法只在**整串是本 Cell 声明过的键**时才是糖。
/// 没声明过的 `g1.W1.Z` 原样透传（那是用户的 Rust，gen 不猜），`build` 仍然退 **2**，
/// 而已经能编的别名读法不许被顺手换成别的名字。
#[test]
fn dotted_read_of_an_undeclared_key_still_fails_the_build() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A);\n\
let items: Vec<i64> = (1..=3i64).collect();\n\
jump and w over items concurrent_limit = 2 group g1;\n\
jump sync g1;\n\
out(\"A=\", g1.W1.A, \"Z=\", g1.W1.Z);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "dotted_undeclared_key");
    assert_eq!(code, 2, "读一个没声明的键仍然要退 2，实际 {code}；输出:\n{text}");
    assert!(
        text.contains("cannot find value `g1`"),
        "没声明的那条点号串要整串原样透传（撞在路径头部 `g1` 上），实际:\n{text}"
    );
    assert!(
        !text.contains("v_a"),
        "已声明的键换成 `v_a` 之后就该编得过，诊断里出现 `v_a` 说明它也被判成了未声明，实际:\n{text}"
    );
}

/// **反面闸门**：跨块引用仍然拦在契约期，而且现在点名的是真理由（句柄在别的块里），
/// 不再是那句"未在本 Cell 创建"。`build` 必须停在 check 之后、什么都不落盘。
#[test]
fn cross_block_group_sync_exits_one_naming_the_real_scope_reason() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let items: Vec<i64> = vec![1i64, 2i64, 3i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; }\n\
jump sync g1;\n\
out(99i64);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
exit go with(x -> A);\n\
";
    let (code, text) = build_with_sink(src, "cross_block_group_sync");
    assert_eq!(code, 1, "跨块的 sync 是契约期错误，退出码应为 1，实际 {code}；诊断:\n{text}");
    assert!(
        text.contains("RSC-E035") && text.contains("创建在别的块里"),
        "要点名真正的原因（组句柄活在那一层块里），实际:\n{text}"
    );
    assert!(
        !text.contains("未在本 Cell 创建"),
        "本 Cell 明明创建了它，这句假话不许再出现在诊断里，实际:\n{text}"
    );
    assert!(
        !tmp_dir().join("cross_block_group_sync.rs").exists(),
        "check 之后不该发射任何生成物（那一份本来编不过）"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-19 的用户路径（2026-10-15 登记，最小那一格不需要拍板）
//
// 改前实测（`target/scratch/batch-p119/`，本树二进制）：
//   · `{ die; }` 收尾          → `RSC-E010 … 分支可达但未收敛`、退 **1**（合法程序被误拒）；
//   · `{ die; } out(7i64); exit go with();` → `check OK: 1 cells, 0 errors` 退 **0**，
//     `build` 也退 **0**、exe 照发，只剩 rustc 一条 `unreachable_code` 经 E900 反映射成警告
//     （顶层同形是 E010 退 1）。两条方向都错，所以两格都要有用户路径的账。
// ---------------------------------------------------------------------------

/// `{ die; }` 收尾这份 DSL 走完整流水线：`build` 退 0、三件产物都落、跑起来打 `3`，
/// 而且产物在 `-D warnings` 下编得过（P1-5 的尺子 ⇒ 兜底 return 没多出来一行）。
#[test]
fn headless_block_die_tail_builds_and_runs() {
    let src = "\
entry main;

cell main;
receive();
out(3i64);
{ die; }
";
    let file = write_tmp("p119_die_tail.rscel", src);
    let out = tmp_dir().join("p119_die_tail.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(
        code, 0,
        "块里那条 die 是合法出口，build 不该被 E010 拦住（退出码 {code}）"
    );
    assert!(rs.exists() && map.exists() && out.exists(), "三件产物都要落");
    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "3",
        "块之前那条 out 必须执行，块之后没有语句"
    );
}

/// `{ die; }` 之后还写语句 ⇒ 必须停在前端：退出码 1（不是走到 rustc 那一步的 2）、
/// 诊断点名「出口语句之后还有语句」并钉在块后那条语句自己上（@ 6:1）、三件产物一个不落。
#[test]
fn dead_code_after_headless_block_terminal_stops_at_the_frontend() {
    let src = "\
entry main;

cell main;
receive();
{ die; }
out(7i64);
exit go with();
";
    let lines = check_diag_lines_of("p119_die_then.rscel", src);
    assert!(
        lines.iter().any(|l| l.starts_with("RSC-E010") && l.contains("之后还有语句，永远不会执行")),
        "要与顶层那一格同一条诊断，实际: {lines:#?}"
    );
    assert!(
        lines.iter().any(|l| l.ends_with("位置: cell main @ 6:1")),
        "位置要落在块后那条 `out` 自己身上（第 6 行），实际: {lines:#?}"
    );

    let file = write_tmp("p119_die_then_build.rscel", src);
    let out = tmp_dir().join("p119_die_then_build.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "E010 是前端错误（退出码 1），不该走到 rustc 那一步的 2");
    assert!(!rs.exists(), "E010 之后不得生成 .rs");
    assert!(!map.exists(), "E010 之后不得生成 .map.json");
    assert!(!out.exists(), "E010 之后不得生成可执行文件");
}

#[test]
fn dead_code_inside_a_headless_block_stops_at_the_frontend() {
    let src = "\
entry main;

cell main;
receive();
{ die;
out(7i64); }
exit go with();
";
    let lines = check_diag_lines_of("p119_die_inside.rscel", src);
    assert!(
        lines.iter().any(|l| l.starts_with("RSC-E010")
            && l.contains("出口语句（第 1 条）之后还有语句，永远不会执行")),
        "块内出口后也要走死代码诊断，实际: {lines:#?}"
    );
    assert!(
        lines.iter().any(|l| l.ends_with("位置: cell main @ 6:1")),
        "位置要落在块内 out 自己身上，实际: {lines:#?}"
    );
    let file = write_tmp("p119_die_inside_build.rscel", src);
    let out = tmp_dir().join("p119_die_inside_build.exe");
    for stale in [&out, &out.with_extension("rs"), &out.with_extension("map.json")] {
        let _ = std::fs::remove_file(stale);
    }
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "块内死代码必须停在前端，实际退出码 {code}");
    assert!(!out.exists() && !out.with_extension("rs").exists() && !out.with_extension("map.json").exists());
}

// ---------------------------------------------------------------------------
// `docs/05` P1-21 的用户路径（2026-10-16 批次：多包别名的**引用侧**作用域判据 RSC-E053）
//
// 改前逐字读数（HEAD 臂 `e4d9fa6956…`，样例 `target/scratch/batch-p121/`）：块里 `jump sync`
// 解包出的别名被块外读到时，`check` 交的是 `check OK: 2 cells, 0 errors` 退 **0**，`build`
// 才退 **2**（rustc `E0425: cannot find value \`v_a\``，E900 反映射点名 `cell main @ 8:1`）
// —— 契约期一条自己的诊断都不发。P1-18 / P1-20 收的是**创建者与 sync** 那一侧（E035 / E044），
// 这一条收的是**引用者**那一侧，判据同一条：块语句就是别名的绑定作用域。
// ---------------------------------------------------------------------------

/// **反面闸门**：块外读那个块里绑定的别名 ⇒ `rscel build` 停在 check 之后、退 **1**、
/// 一条 `RSC-E053` 点名引用位置，三件产物一个不落。改前这一格是"check 放行 + rustc 编不过"。
#[test]
fn multi_pkg_alias_escape_outside_its_block_exits_one_at_the_frontend() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64, 3i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }\n\
out(\"A=\", a);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_escape_outside_block");
    assert_eq!(
        code, 1,
        "越界引用是契约期错误，不该走到 rustc（改前这里是 2），实际 {code}；诊断:\n{text}"
    );
    assert!(
        text.contains("RSC-E053") && text.contains("在绑定作用域之外被引用"),
        "要点名别名 `a` 与其绑定作用域，实际:\n{text}"
    );
    assert!(
        !text.contains("RSC-E900") && !text.contains("生成位置"),
        "既然契约期拦住了，就不该走到 rustc、更不该有反映射那一条（诊断正文里作为\
         \"改法代价\"提到 E0425 是另一回事，这里按反映射的渲染标记判），实际:\n{text}"
    );
    assert!(
        !tmp_dir().join("alias_escape_outside_block.rs").exists(),
        "check 之后不该发射任何生成物（那一份本来编不过）"
    );
}

/// 正面那一半：两个兄弟块各自创建、各自 sync、各自读别名 ⇒ 真实 `rscel build` 编得过，
/// 产物打出 `x= 2` 与 `y= 4`。这一格改前改后**逐字相同**（都是退 0 同输出），
/// 它钉的是 E053 没有把合法形状一起收掉 —— 只钉"整份 body 里有没有 sync"那种写法
/// 过不了这一格，只钉 `out` 那一支过不了 `let` 那一格。
#[test]
fn two_sibling_blocks_binding_the_same_alias_build_and_run() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items_a: Vec<i64> = vec![1i64, 2i64];\n\
let items_b: Vec<i64> = vec![3i64, 4i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items_a concurrent_limit = 2 group g1; jump sync g1; out(\"x=\", a); }\n\
if n > 1 { jump and w over items_b concurrent_limit = 2 group g1; jump sync g1; out(\"y=\", a); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "sibling_block_alias_reads");
    assert_eq!(code, 0, "两块各自绑定各自读是合法形状（退出码 {code}）；输出:\n{text}");
    let exe = tmp_dir().join("sibling_block_alias_reads.exe");
    let output = std::process::Command::new(&exe)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        stdout.contains("x= 2") && stdout.contains("y= 4"),
        "每个块取回自己那个组的第一槽位（1+1=2 / 3+1=4），实际 {stdout:?}"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-36 的用户路径（2026-10-19 批次：E053 的第二种拼法 —— 点号全路径的越界）
//
// 同一形状换拼法就走两条不同的路，是这一族改前的全部症状：`receive(g1.W1.A) as (a)` +
// 块外读 `a` 退 **1**（P1-21 那份判据认得别名），而块外读 `g1.W1.A` 退 **0** 放行、
// 到 `build` 才由 rustc 报 `E0425: cannot find value \`v_a\``（E900 反映射）退 **2**。
// 改前逐字读数出自 HEAD 臂（commit `9b5c882` 现编，`rscel-before.exe`），样例
// `target/scratch/p136/dotted_out_of_scope.rscel`。
// ---------------------------------------------------------------------------

/// **反面闸门**：块里 sync、块外按点号全路径读 ⇒ 真实 `rscel build` 停在 check 之后、
/// 退 **1**、一条 `RSC-E053` 点名引用位置，三件产物一个不落。
#[test]
fn dotted_multi_pkg_read_escape_outside_its_block_exits_one_at_the_frontend() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A);\n\
let items: Vec<i64> = vec![1i64, 2i64, 3i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }\n\
out(\"A=\", g1.W1.A);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "dotted_escape_outside_block");
    assert_eq!(
        code, 1,
        "点号读法的越界与别名那一拼是同一条判据，不该走到 rustc（改前这里是 2），实际 {code}；诊断:\n{text}"
    );
    assert!(
        text.contains("RSC-E053") && text.contains("在绑定作用域之外被引用"),
        "无 `as` 时点名的是键名 `A`（gen 那侧也是它换成 `v_a`），实际:\n{text}"
    );
    assert!(
        text.contains("g1.W1.A"),
        "诊断要按用户写下的那串全路径点名槽位，实际:\n{text}"
    );
    assert!(
        !text.contains("RSC-E900") && !text.contains("生成位置"),
        "契约期拦住了就不该有反映射那一条，实际:\n{text}"
    );
    assert!(
        !tmp_dir().join("dotted_escape_outside_block.rs").exists(),
        "check 之后不该发射任何生成物（那一份本来编不过）"
    );
}

/// 正面那一半：同一条点号读法写在**那条 sync 之后、同一层块里** ⇒ 真实 `rscel build`
/// 编得过、产物跑出 `A= 2`。这一格钉的是新识别没有写成"点号读法一律不许"。
#[test]
fn dotted_read_inside_the_binding_block_builds_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A);\n\
let items: Vec<i64> = vec![1i64, 2i64, 3i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out(\"A=\", g1.W1.A); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "dotted_read_in_binding_block");
    assert_eq!(code, 0, "同块内先 sync 后点号读是 §6.5 承诺的合法写法（退出码 {code}）；输出:\n{text}");
    let exe = tmp_dir().join("dotted_read_in_binding_block.exe");
    let output = std::process::Command::new(&exe)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        stdout.contains("A= 2"),
        "第一槽位那个实例回的是 1+1=2，实际 {stdout:?}"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-23 的用户路径（2026-10-16 批次：D2 的**入边实参**传播跟上 §3.5.2 块语句）
//
// 改前逐字读数（HEAD 臂 `f744ba07…`，样例 `target/scratch/batch-p123/`）：块里那条
// `jump w go with(7i64 -> x)` 的实参不进 `TypeEnv` 那张表 ⇒ `check` 交的是
// `check OK: 2 cells, 0 errors` 退 **0**，`build` 才退 **2** 报
// `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`（D2 那句"推不出就要求注解"）。
// 同一形状把那条 jump 写在顶层（`s02_toplevel_control.rscel`）两臂**逐字相同**：退 **0**、
// 跑出 `w got= 7` ⇒ 差的从来只是那圈扫描的覆盖面，不是语义。
// 判据与 P1-20（多包键那一支）同一条，本批没有新裁定。
// ---------------------------------------------------------------------------

/// 块里那条 `jump` 的实参喂出一个无注解的 receive 键 ⇒ 真实 `rscel build` 编得过、
/// 产物跑出 `w got= 7`。这一格走完整流水线：check 的入边/契约校验、gen 的 D2 传播、
/// rustc 三段都得对上，任何一侧没跟上都拿不到产物。
#[test]
fn block_scoped_jump_argument_propagates_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { jump w go with(7i64 -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_jump_argument");
    assert_eq!(
        code, 0,
        "块里那条 jump 的实参也是 w.x 的一条入边，build 不该退 2（退出码 {code}）；诊断:\n{text}"
    );
    let exe = tmp_dir().join("block_jump_argument.exe");
    let output = std::process::Command::new(&exe)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "w got= 7",
        "块里传出去的 7i64 必须原样到达 w 的形参"
    );
}

/// **反面闸门**：块里那条 `jump` 的实参**不得覆盖**显式注解（D2 第一规则）。
/// `receive(x: String)` + 块里 `jump w go with(7i64 -> x)` ⇒ 两臂都退 **2**，但必须退在
/// rustc 的类型不匹配上（注解生效了、调用点不匹配），而不是那句"无法确定类型"
/// （那一条意味着注解被这条 widening 冲掉了）。
#[test]
fn block_scoped_jump_argument_does_not_override_annotation() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { jump w go with(7i64 -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: String);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_jump_vs_annotation");
    assert_eq!(code, 2, "注解与实参冲突是运行期编不过，退出码应为 2，实际 {code}；诊断:\n{text}");
    assert!(
        !text.contains("无法确定类型"),
        "注解已经给了类型，D2 那句\"要求注解\"不该被这条实参冲出来，实际:\n{text}"
    );
    assert!(
        text.contains("RSC-E900") && text.contains("mismatched types"),
        "要停在 rustc 的类型不匹配那一条上（说明 x 用的就是注解那个 String），实际:\n{text}"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-25 ① 的用户路径（2026-10-16 批次：E053 的读取识别跟上闭包体）
//
// 改前逐字读数（HEAD 臂 `74ef091e…`，样例 `target/scratch/batch-p125/`）：别名读法写在
// 闭包体里（`|q| a + q`）时 `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2**
// （rustc `E0425: cannot find value \`v_a\``）。缺的是 C4 那份词法扫描对**形参表收尾竖线**
// 之后那一段的识别，作用域判据本身一字未改。
// ---------------------------------------------------------------------------

/// 块外那句闭包体里读别名 ⇒ 真实 `rscel build` 停在契约期、退 **1**、
/// 一条 `RSC-E053` 点名引用行，生成物不落。改前这一格退 **2**（走到 rustc 才发现）。
#[test]
fn multi_pkg_alias_read_in_a_closure_body_exits_one_at_the_frontend() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let once: Vec<i64> = vec![5i64, 6i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }\n\
let sum = once.iter().map(|q| a + q).sum::<i64>();\n\
out(\"sum=\", sum);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_read_in_closure_body");
    assert_eq!(
        code, 1,
        "越界引用要在契约期拦住，不该走到 rustc（改前这里是 2），实际 {code}；诊断:\n{text}"
    );
    assert!(
        text.contains("RSC-E053") && text.contains("在绑定作用域之外被引用"),
        "要点名别名 `a` 与它绑定的那一层块，实际:\n{text}"
    );
    assert!(
        !text.contains("RSC-E900"),
        "契约期就拦住了，不该有 E900 反映射那一条，实际:\n{text}"
    );
    assert!(
        !tmp_dir().join("alias_read_in_closure_body.rs").exists(),
        "check 之后不该发射任何生成物（那一份本来编不过）"
    );
}

/// 正面那一半：闭包体在**绑定作用域里**读别名 ⇒ 真实 `rscel build` 编得过、跑出 `sum= 15`
/// （`once = [5, 6]`，`a` 取回第一槽位 `1 + 1 = 2`）。这一格改前改后**逐字相同**，
/// 它钉的是新识别只把"读取"放进来、没有把合法形状一起收掉。
#[test]
fn multi_pkg_alias_read_in_a_closure_in_scope_builds_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let once: Vec<i64> = vec![5i64, 6i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; let sum = once.iter().map(|q| a + q).sum::<i64>(); out(\"sum=\", sum); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_read_in_closure_in_scope");
    assert_eq!(code, 0, "同块内 sync 之后的闭包体读别名是合法的（退出码 {code}）；输出:\n{text}");
    let exe = tmp_dir().join("alias_read_in_closure_in_scope.exe");
    let output = std::process::Command::new(&exe)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "sum= 15",
        "(5+2) + (6+2) = 15：别名取的是第一槽位 1+1=2"
    );
}

#[test]
fn multi_pkg_alias_read_in_a_block_expression_exits_one_at_the_frontend() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }\n\
let z = { a };\n\
out(\"z=\", z);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_read_in_block_expression");
    assert_eq!(code, 1, "块表达式越界要停在契约期，实际 {code}；诊断:\n{text}");
    assert!(text.contains("RSC-E053") && text.contains("在绑定作用域之外被引用"), "实际:\n{text}");
    assert!(!text.contains("RSC-E900"), "不该走到 rustc 才报错，实际:\n{text}");
    assert!(!tmp_dir().join("alias_read_in_block_expression.rs").exists());
}

#[test]
fn multi_pkg_alias_read_in_a_block_expression_in_scope_builds_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out(\"z=\", { a + 1i64 }); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_read_in_block_expression_in_scope");
    assert_eq!(code, 0, "同块内 sync 之后的块表达式读别名应编得过，实际 {code}；诊断:\n{text}");
    let output = std::process::Command::new(tmp_dir().join("alias_read_in_block_expression_in_scope.exe"))
        .output()
        .expect("应该能执行生成物");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "z= 3");
}

#[test]
fn multi_pkg_alias_read_in_a_match_arm_exits_one_at_the_frontend() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }\n\
let z = match n { m => { a + m } };\n\
out(\"z=\", z);\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_read_in_match_arm");
    assert_eq!(code, 1, "match 臂越界要停在契约期，实际 {code}；诊断:\n{text}");
    assert!(text.contains("RSC-E053") && text.contains("在绑定作用域之外被引用"), "实际:\n{text}");
    assert!(!text.contains("RSC-E900"), "不该走到 rustc 才报错，实际:\n{text}");
    assert!(!tmp_dir().join("alias_read_in_match_arm.rs").exists());
}

#[test]
fn multi_pkg_alias_read_in_a_match_arm_in_scope_builds_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A) as (a);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out(\"z=\", match n { m if m > 0 => { a + m }, _ => 0i64 }); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: i64);\n\
let v = x + 1i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "alias_read_in_match_arm_in_scope");
    assert_eq!(code, 0, "同块内 sync 之后的 match 臂读别名应编得过，实际 {code}；诊断:\n{text}");
    let output = std::process::Command::new(tmp_dir().join("alias_read_in_match_arm_in_scope.exe"))
        .output()
        .expect("应该能执行生成物");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "z= 5");
}

// ---------------------------------------------------------------------------
// `docs/05` P1-26 的用户路径（2026-10-16 批次：`jump and … over <coll>` 的**元素类型**
// 进 D2 的入边传播）
//
// 改前逐字读数（HEAD 臂 `2fadd53705…`，样例 `target/scratch/batch-p126/`）：目标那个
// 没有注解的 receive 键推不出类型 ⇒ `check OK: 2 cells, 0 errors` 退 **0**、`build` 退
// **2** 报 `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`。同一形状把
// `receive(x: i64)` 写上注解（`bench/pipeline_and.rscel` 的 worker 就是这一格）两臂**逐字
// 相同** ⇒ 缺的从来只是那张表少了一支，不是语义要新定。
// 判据不新写：§7.1 的等价展开真把元素发进目标那一个空着的形参位，落位规则与生成器
// `emit_group_spawn` 的 `item_at` 同源；D2"绝不猜"那一条由 map/flat_map 与认不出壳两处
// 闸门守着。
// ---------------------------------------------------------------------------

/// 正面那一格：块里那条 `jump and w over items` 的元素类型喂出 `w.x` ⇒ 真实
/// `rscel build` 编得过、产物跑出 `sum= 23`（元素 1、2 各加 10，两槽位按集合顺序取回）。
#[test]
fn and_over_element_type_propagates_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive(g1.W1.A, g1.W2.A) as (a, b);\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
let n = 3i64;\n\
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out(\"sum=\", a + b); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
let v = x + 10i64;\n\
exit go with(v -> A);\n\
";
    let (code, text) = build_with_sink(src, "and_over_element");
    assert_eq!(
        code, 0,
        "over 元素是 w.x 的一条入边，build 不该退 2（退出码 {code}）；诊断:\n{text}"
    );
    let exe = tmp_dir().join("and_over_element.exe");
    let output = std::process::Command::new(&exe)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "sum= 23",
        "两个派生实例各拿到自己那个元素（1+10、2+10），实际 {output:?}"
    );
}

/// **反面闸门之一**（D2 绝不猜）：`|> map(…)` 换掉元素类型，而闭包的返回类型在这张表里
/// 没有来源 ⇒ 照旧落到"要求注解"，退 **2** 并点名那个键。把 `over_element_type` 里那道
/// `any(Map | FlatMap)` 闸门摘掉，这一格就换成一份 rustc 的类型错误（凭猜测的 `i64`）。
#[test]
fn a_mapping_over_pipeline_still_demands_an_annotation() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
jump and w over items |> map(|v| v.to_string()) concurrent_limit = 2 group g1;\n\
jump sync g1;\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"x=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "and_over_map");
    assert_eq!(code, 2, "map 之后的元素类型推不出，必须要求注解，实际 {code}；诊断:\n{text}");
    assert!(
        text.contains("无法确定类型") && text.contains("receive 键 `x`"),
        "要停在 D2 那句\"要求注解\"上并点名缺的键，实际:\n{text}"
    );
}

/// **反面闸门之二**（注解优先）：`receive(x: String)` + `over items`（`Vec<i64>`）⇒
/// 传播不许覆盖注解。两臂都退 **2**，但必须退在 rustc 的类型不匹配上，而不是那句
/// "无法确定类型"（那一条意味着注解被 over 元素冲掉了）。
#[test]
fn and_over_element_does_not_override_annotation() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let items: Vec<i64> = vec![1i64, 2i64];\n\
jump and w over items concurrent_limit = 2 group g1;\n\
jump sync g1;\n\
exit go with();\n\
\n\
cell w;\n\
receive(x: String);\n\
out(\"x=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "and_over_vs_annotation");
    assert_eq!(code, 2, "注解与元素类型冲突是运行期编不过，退出码应为 2，实际 {code}；诊断:\n{text}");
    assert!(
        !text.contains("无法确定类型"),
        "注解已经给了类型，D2 那句\"要求注解\"不该被 over 元素冲掉，实际:\n{text}"
    );
    assert!(
        text.contains("RSC-E900") && text.contains("mismatched types"),
        "要停在 rustc 的类型不匹配那一条上（说明 x 用的就是注解那个 String），实际:\n{text}"
    );
}

// ===========================================================================
// `docs/05` P1-27 ① 的用户路径（2026-10-16 批次：D2 规则 6 跟上 §3.5.2 块语句里的 `let`）
//
// 与 P1-23 差的不是同一处：那一批把**入边实参**（jump 那一侧）送进了块语句，本批补的是
// **右值绑定**（let 那一侧）。改前逐字读数（样例 `target/scratch/batch-p127/samples/`）：
// `if n > 0 { let v = 7i64; jump w go with(v -> x); }` ⇒ `check OK: 2 cells, 0 errors` 退 **0**、
// `build` 退 **2** 报 `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`；同一形状把
// `let v` 搬到顶层（`s02_top_let_control.rscel`）两臂逐字相同、跑出 `w got= 7`。
// 判据不新增：用的还是 P1-20 那句「块语句就是绑定作用域」+ Rust 的词法作用域。
// 同名遮蔽那一格本批**不动**（`resolve_in` 没有引用位置），见 `s05` / `s06` 两臂逐字相同。
// 〔2026-10-17 追记：这一格后来由 P1-27 ② (a) 的位置裁决接管，`s05` 改后退 **0**，
//   见下面「(a) 的用户路径」那一节；本段是 ① 那批的当时读数，不改写。〕
// ---------------------------------------------------------------------------

/// 块里那条 `let` 的右值喂出一个无注解的 receive 键 ⇒ 真实 `rscel build` 编得过、
/// 产物跑出 `w got= 7`。整条流水线都要跟上：check 的契约、gen 的 D2 传播、rustc 三段。
#[test]
fn block_scoped_let_argument_propagates_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { let v = 7i64; jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_let_argument");
    assert_eq!(
        code, 0,
        "块里那条 let 的右值也是 w.x 的一条入边来源，build 不该退 2（退出码 {code}）；诊断:\n{text}"
    );
    let exe = tmp_dir().join("block_let_argument.exe");
    let output = std::process::Command::new(&exe)
        .output()
        .expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "w got= 7",
        "块里绑上的 7i64 必须原样到达 w 的形参"
    );
}

/// **反面闸门之一**（D2 绝不猜）：两个平级块各绑一个同名 `let` 而**写法不同** ⇒
/// 判不出实参取用的是哪一个，照旧落到"要求注解"，退 **2** 并点名那个键。
/// 摘掉 `find_let_rhs` 里"各块写法完全一致才采纳"那一句，这一格会换成一份凭猜的
/// `i64` ⇒ 第二个块的 `String` 实参撞 rustc 类型错误。
///
/// **P1-27 ② (a) 之后本条翻面**（2026-10-17）：位置穿进来之后"判不出"就不成立了 ——
/// 每条边各自唯一确定，第一条边签下 `i64`，第二条边的 `String` 撞 rustc `E0308`。
/// 退出码仍是 **2**，但诊断从 rscel 那句"无法确定类型"换成 rustc 的类型不匹配。
///
/// **P1-28 之后本条再翻一次**（2026-10-17，同日）：契约期补上了"同一个键收到两种类型"
/// 那条规则 ⇒ 退出码从 rustc 的 **2** 前移到前端的 **1**，诊断换成 `RSC-E054`，
/// 而且不再走到 rustc（`mismatched types` 因此消失）。位置也从"那一行的行首 8:10"
/// 变成"那条实参自己 8:52"。这一格与 `receive_type_conflict_is_caught_before_rustc`
/// 是同一份源码的两处读数（那条从产物与退出码看，这条从诊断文本的**变迁**看）。
#[test]
fn two_differently_written_block_bindings_each_reach_their_own_edge() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
let m = 4i64;\n\
if n > 0 { let v = 7i64; jump w go with(v -> x); }\n\
if m > 0 { let v = \"s\".to_string(); jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_let_two_bindings");
    assert_eq!(
        code, 1,
        "两条入边给同一个键签下不同类型 ⇒ 前端就拦下（E054），实际 {code}；诊断:\n{text}"
    );
    assert!(
        text.contains("RSC-E054") && text.contains("互相矛盾"),
        "要停在契约期的那条新码上，实际:\n{text}"
    );
    assert!(
        !text.contains("mismatched types"),
        "E054 在前端就退了，不该再走到 rustc，实际:\n{text}"
    );
    assert!(
        !text.contains("无法确定类型"),
        "位置裁决之后这一格推得出了，不该再退回\"要求注解\"，实际:\n{text}"
    );
}

// ===========================================================================
// `docs/05` P1-27 ② (b) 的用户路径（2026-10-16 批次：D2 规则 1 跟上 §3.5.2 块语句里的**注解**）
//
// 与 ① 差的不是同一处：① 补的是块内 `let` 的**右值**（规则 6），本批补的是块内 `let` 的
// **类型注解**（规则 1）。改前逐字读数（样例 `target/scratch/batch-p127b/samples/`）：
// `if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }` ⇒
// `check OK` 退 **0**、`build` 退 **2** 报 `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`)无法确定类型`；
// 同一条 `let` 搬到顶层（`s10_annotated_top_let.rscel`）本来就退 **0**、跑出 `len= 3`。
// 这一格的右值本身推不出（规则 5 不认 `collect`）⇒ 注解是唯一的类型来源，被扫描面挡住就没救。
// 同名遮蔽那一格本批**不动**（`resolve_in` 没有引用位置 = P1-27 ② (a)），见下面第二道闸门。
// 〔2026-10-17 追记：(a) 已落地，下面那两道闸门都按位置裁决**翻面**了（各自的原名与翻面理由
//   写在它们的文档注释里）；本段是 (b) 那批的当时读数，不改写。〕
// ---------------------------------------------------------------------------

/// 块里那条**带注解** `let` 喂出一个无注解的 receive 键 ⇒ 真实 `rscel build` 编得过、
/// 产物跑出 `len= 3`。改前这一格退 **2**（样例 `s09`）。
#[test]
fn an_annotated_let_inside_a_block_propagates_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"len=\", x.len());\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_annotated_let");
    assert_eq!(
        code, 0,
        "块里那条 let 的注解也是 w.x 的一条类型来源，build 不该退 2（退出码 {code}）；诊断:\n{text}"
    );
    let exe = tmp_dir().join("block_annotated_let.exe");
    let output =
        std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "len= 3",
        "注解写明的 Vec<i64> 必须原样落到 w 的形参上（三个元素）"
    );
}

/// D6 允许块内再写 `extern rust{}` ⇒ 那一层里的带注解 `let` 同样是本 Cell 的局部绑定，
/// 与顶层 `extern rust{}` 同口径。样例 `s21`：改前退 **2**，改后退 **0** 并跑出 `len= 3`。
#[test]
fn an_annotated_let_in_a_block_scoped_extern_rust_propagates_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { extern rust{ let v: Vec<i64> = (1..=3i64).collect(); } jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"len=\", x.len());\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_extern_annotated_let");
    assert_eq!(code, 0, "块内 extern rust 里的注解也是类型来源，实际 {code}；诊断:\n{text}");
    let exe = tmp_dir().join("block_extern_annotated_let.exe");
    let output =
        std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "len= 3");
}

/// **反面闸门之一**（D2 绝不猜）：两个平级块给同一个名字写**不同**的注解 ⇒ 判不出实参取用的是
/// 哪一个，照旧落到"要求注解"，退 **2** 并点名那个键。摘掉 `find_let_annotation` 末尾那句
/// "各块注解完全一致才采纳"，这一格会换成一份凭猜的 `Vec<i64>`。
///
/// **P1-27 ② (a) 之后本条翻面**（2026-10-17）：与上面那格同族同因 —— 每个引用点各自唯一确定，
/// 第一条边签下 `Vec<i64>`，第二条边的 `Vec<String>` 撞 rustc `E0308`；退出码仍是 **2**，
/// 诊断换人（样例 `s16`：改前"无法确定类型"、改后 `mismatched types`）。
///
/// **P1-28 之后本条再翻一次**（2026-10-17，同日）：与上面那格同一批 —— 退出码 **2 → 1**，
/// 诊断换成 `RSC-E054`（两侧类型 `Vec<i64>` / `Vec<String>` 都点名），不再走到 rustc。
/// 注意两侧的 `Vec<…>` 都出自**块内注解**（D2 规则 1，Exact），所以这一格也顺带钉住
/// "注解来的类型照样能当矛盾证据"——`Resolve::Approx` 那道闸门滤掉的只是按运算符猜的那一种。
#[test]
fn two_blocks_annotating_a_name_differently_each_reach_their_own_edge() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
let m = 4i64;\n\
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }\n\
if m > 0 { let v: Vec<String> = Vec::new(); jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"len=\", x.len());\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_annotated_two_bindings");
    assert_eq!(
        code, 1,
        "两条入边给同一个键签下不同类型 ⇒ 前端就拦下（E054），实际 {code}；诊断:\n{text}"
    );
    assert!(
        text.contains("RSC-E054") && text.contains("Vec<i64>") && text.contains("Vec<String>"),
        "两侧的类型文本都要点名，实际:\n{text}"
    );
    assert!(
        !text.contains("mismatched types") && !text.contains("无法确定类型"),
        "既不该走到 rustc，也不该退回\"要求注解\"，实际:\n{text}"
    );
}

/// **反面闸门之二**（(b) 那批"严格加性"的承重点）：顶层已经绑了同一个名字（**无注解但推得出**）
/// ⇒ 块内注解不去顶替它，答案仍是顶层那个 `String`，于是块里传出去的 `Vec<i64>` 撞 rustc 的
/// 类型不匹配（样例 `s17`，(b) 那批两臂都退 **2**、都停在 `mismatched types`）。
///
/// **P1-27 ② (a) 之后本条翻面**（2026-10-17）：引用点写在块里 ⇒ 取块里那条带注解的绑定，
/// `s17` 改后退 **0** 并跑出 `outer= s` + `len= 3`。翻面的依据不是"块内优先"这种新口径，
/// 而是那个引用点确实在块里（Rust 的词法作用域）。
/// 改名前叫 `a_top_level_binding_is_not_overridden_by_a_block_annotation`。
#[test]
fn a_block_annotation_reaches_the_edge_written_inside_that_block() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
let v = \"s\".to_string();\n\
out(\"outer=\", v);\n\
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"len=\", x.len());\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_annotation_vs_top_level_binding");
    assert_eq!(
        code, 0,
        "引用点在块里 ⇒ 取块里那条注解，build 不该退 2（实际 {code}）；诊断:\n{text}"
    );
    let exe = tmp_dir().join("block_annotation_vs_top_level_binding.exe");
    let output =
        std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    // `out(a, b)` 在每个实参后面补一个空格 ⇒ 逐行 trim_end 再比。
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().map(str::trim_end).collect();
    assert_eq!(lines, ["outer= s", "len= 3"]);
}

// ===========================================================================
// `docs/05` P1-27 ② (a) 的用户路径（2026-10-17 批次：引用位置穿进 D2 的 `let` 查找）
//
// 与 ① / (b) 差的不是扫描面，而是**判据方向**：那两批把块里的 `let` 纳进来（右值 / 注解），
// 但同名冲突一律交回顶层那个答案（保守回落，"绝不猜"）；本批把**引用点**穿进去，
// 于是"哪一个绑定算数"由 Rust 的词法作用域裁：内层遮蔽外层、同层靠后遮蔽靠前、
// 已闭合的花括号里的绑定对块外不可见。样例 `target/scratch/batch-p127c/samples/`，
// 改前逐字读数（31 格 × check/build）钉在 `probe-before-table.txt`：
// `s22`（一份 Cell 两个引用点各取一个同名绑定）改前退 **2** 撞 `E0308`、改后退 **0**；
// `s23`（块外引用点取块里的名字）改前退 **2** 撞 `E0425 cannot find value`、改后退 **2** 但停在
// rscel 自己那句"无法确定类型"上 —— 两臂都退 2，改后不再把锅甩给 rustc。
// ---------------------------------------------------------------------------

/// (a) 的**承重新格**：同一份 Cell 里两个引用点各取一个同名绑定 ⇒ 两条入边签下**不同**类型。
/// 这一格是位置感知唯一能答对、任何"整份 Cell 找第一个/最后一个"都必错的形状
/// （样例 `s22`：改前退 **2** 撞 `E0308`，改后退 **0**）。
#[test]
fn two_references_to_one_name_each_reach_their_own_edge() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 0i64;\n\
let v = \"s\".to_string();\n\
out(\"outer=\", v);\n\
if n > 0 { let v = 7i64; jump w go with(v -> x); }\n\
jump u go with(v -> y);\n\
\n\
cell u;\n\
receive(y);\n\
out(\"u len=\", y.len());\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "two_refs_two_types");
    assert_eq!(
        code, 0,
        "块里那个引用点取 i64、块外那个取 String，两条边各自都推得出（实际 {code}）；诊断:\n{text}"
    );
    let exe = tmp_dir().join("two_refs_two_types.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    // `out(a, b)` 在每个实参后面补一个空格 ⇒ 逐行 trim_end 再比。
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().map(str::trim_end).collect();
    assert_eq!(
        lines,
        ["outer= s", "u len= 1"],
        "n = 0 ⇒ 块里那条边运行时不走，但它的形参类型仍必须签成 i64 才编得过"
    );
}

/// **反面闸门**（(a) 的另一半，别只测"内层赢"）：块已经闭合 ⇒ 它里面的绑定对块外的引用点
/// **不可见**，落到 D2 那句"要求注解"上（样例 `s23`）。改前这一格会从块里捞出 `7i64`
/// 并签给一个 Rust 根本看不见的名字 ⇒ 退 **2** 撞 `E0425 cannot find value`；
/// 改后同样退 **2**，但说话的是 rscel 自己。
#[test]
fn a_block_binding_does_not_leak_to_a_reference_outside_the_block() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { let v = 7i64; out(\"inner=\", v); }\n\
jump w go with(v -> x);\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_binding_not_visible_outside");
    assert_eq!(code, 2, "块外那个引用点看不见块里的绑定 ⇒ 要求注解，实际 {code}；诊断:\n{text}");
    assert!(
        text.contains("无法确定类型") && text.contains("receive 键 `x`"),
        "要停在 D2 那句\"要求注解\"上并点名缺的键，实际:\n{text}"
    );
    assert!(
        !text.contains("E0425"),
        "不该再把\"这个名字在这一处不存在\"甩给 rustc 去说（改前正是 E0425），实际:\n{text}"
    );
}

/// **反面闸门**（右值递归站在**它自己那条 `let` 的位置**上，不是引用点的位置）：
/// `if n > 0 { let a = v; let v = 7i64; jump w go with(a -> x); }` 里 `a` 的右值 `v` 在
/// `let a` 那一处还没生效（Rust 会报 `E0425`）⇒ `w.x` 推不出，停在 D2 那句"要求注解"上
/// （样例 `s30`：改前退 **2** 撞 `E0425`，改后同样退 **2**，但说话的是 rscel 自己）。
/// 摘掉右值递归那一句截链（`&visible[at..]` 换成整份 `visible`），这一格会红 ——
/// 它会拿**后面**那条 `let v = 7i64` 当答案，签出一个在那一处根本不存在的名字
/// （`ty.rs` 那一侧的 `a_rhs_is_resolved_where_its_own_let_sits` 是同一刀的单测版）。
#[test]
fn a_rhs_does_not_borrow_a_binding_declared_after_its_own_let() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { let a = v; let v = 7i64; jump w go with(a -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "rhs_at_its_own_let_point");
    assert_eq!(code, 2, "那条 let 的位置上 v 还没生效 ⇒ 要求注解，实际 {code}；诊断:\n{text}");
    assert!(
        text.contains("无法确定类型") && text.contains("receive 键 `x`"),
        "要停在 D2 那句\"要求注解\"上并点名缺的键，实际:\n{text}"
    );
    assert!(
        !text.contains("E0425"),
        "不该再把\"这个名字在那一处不存在\"甩给 rustc 去说（改前正是 E0425），实际:\n{text}"
    );
}

/// 同一层里**靠后**的 `let` 遮蔽靠前的 ⇒ 引用点取最后那一条（样例 `s25`：改前退 **2** 撞
/// `E0308`，改后退 **0**）。改前那把尺子是"整份 body 里第一个同名命中"，与 Rust 相反。
#[test]
fn the_last_binding_at_one_level_reaches_the_edge() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let v = 7i64;\n\
let v = \"s\".to_string();\n\
out(\"v=\", v);\n\
jump w go with(v -> x);\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w len=\", x.len());\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "last_binding_at_one_level");
    assert_eq!(code, 0, "同层靠后的绑定遮蔽靠前的（实际 {code}）；诊断:\n{text}");
    let exe = tmp_dir().join("last_binding_at_one_level.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    // `out(a, b)` 在每个实参后面补一个空格 ⇒ 逐行 trim_end 再比。
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().map(str::trim_end).collect();
    assert_eq!(lines, ["v= s", "w len= 1"]);
}

/// 块内 `extern rust{}` 里的 `let` **右值**也是本层的一条绑定（样例 `s28`：改前退 **2**
/// 报"无法确定类型"，改后退 **0** 跑出 `w got= 7`）。改前只有**注解**那一支认块内
/// `extern rust{}`（(b) 那批的 `s21`），右值那一支不认 ⇒ 同一段文本两种口径；
/// 统一的可见片段链把这处不对称抹平了。顶层那一份（`s29`）由 `ty.rs` 的单测钉住。
#[test]
fn a_let_rhs_inside_an_extern_rust_block_reaches_the_edge() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { extern rust{ let v = 7i64; } jump w go with(v -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_extern_let_rhs");
    assert_eq!(code, 0, "块内 extern rust 里的右值也是类型来源（实际 {code}）；诊断:\n{text}");
    let exe = tmp_dir().join("block_extern_let_rhs.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "w got= 7");
}

// ---------------------------------------------------------------------------
// `docs/05` P1-27 ② (c) 的用户路径（2026-10-17 批次：D2 规则 4 的 `fn` 签名跟上 §3.5.2 块语句）
//
// 改前逐字读数（改前臂 `92591caa8a87da4c…`，样例 `target/scratch/batch-p127d/`）：块里那个
// `extern rust{ fn helper() -> i64 { 7 } }` 进不了 `cell_fn_returns` 的扫描面（它只看 `cell.body`
// 顶层的 `Stmt::RawRust` 与 `Stmt::ExternRustBlock`）⇒ `check` 退 **0**、`build` 退 **2** 报
// 「cell `w` 的 receive 键 `x`（别名 `x`）无法确定类型」、`.rs` 是那 2 行 `compile_error!`；
// 同一个 `extern rust{}` 搬到 Cell 顶层本来就推得出（规则 4 今天就在）。
// 裁定值 = 块内 `fn` 算**遮蔽**不算歧义，依据 `docs/02` §12.1 规则 4 那句「Cell 内的声明遮蔽
// 顶层同名 item（与 Rust 的词法作用域一致）」，块内是同一把尺子的再下一层。
// ---------------------------------------------------------------------------

/// 块里那个 `extern rust{}` 声明的 `fn` 够得到**写在同一块里**的那条入边 ⇒ 真实 `rscel build`
/// 编得过、产物跑出 `w got= 7`（样例 `s20`：改前退 **2**）。
#[test]
fn a_fn_declared_inside_a_block_reaches_the_edge_and_runs() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { extern rust{ fn helper() -> i64 { 7 } } jump w go with(helper() -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_fn_signature");
    assert_eq!(code, 0, "块内 extern rust 的 fn 签名是 D2 规则 4 的来源（实际 {code}）；诊断:\n{text}");
    let exe = tmp_dir().join("block_fn_signature.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "w got= 7");
}

/// 块内 `fn` **遮蔽** Cell 顶层那个同名 item ⇒ 写在那一块**里**的入边拿到内层的 `i64`
/// （样例 `s32`：改前那条边被顶层的 `String` 签下、实参是 `i64` ⇒ 撞 rustc `E0308`，退 **2**）。
///
/// 为什么"内层赢"与"块外仍走外层"是**两条**测试而不是一条：块里那条 plain `jump` 也是终止语句
/// （§5.3 那条口径在块里同样成立，实测样例 `s08` 两块各一条 jump 只打出一次），一份程序里
/// 跑不到第二条边 ⇒ 两半各写一份，各自跑到产物。
#[test]
fn a_block_fn_shadows_the_cell_level_one_on_the_edge_inside_it() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
extern rust{ fn pick() -> String { \"outer\".to_string() } };\n\
if n > 0 { extern rust{ fn pick() -> i64 { 7 } } jump wi go with(pick() -> x); }\n\
exit go with();\n\
\n\
cell wi;\n\
receive(x);\n\
out(\"inner=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_fn_shadow_inner");
    assert_eq!(code, 0, "块内那个 fn 遮蔽顶层同名 item（实际 {code}）；诊断:\n{text}");
    let exe = tmp_dir().join("block_fn_shadow_inner.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "inner= 7");
}

/// 遮蔽只在那一块**里面**成立：写在块外的引用点仍走 Cell 顶层那个 `fn`（样例 `s39`，两臂逐字
/// 相同 ⇒ 这一格钉的是"块内声明不许漏到块外"）。断言用 `x.len()` 而不是直接打 `x`：
/// 万一内层那个 `i64` 漏出来签下这条边，`.len()` 就编不过（退 **2**），闸门才有牙齿。
#[test]
fn a_reference_outside_the_block_still_uses_the_cell_level_fn() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
extern rust{ fn pick() -> String { \"outer\".to_string() } };\n\
if n > 0 { extern rust{ fn pick() -> i64 { 7 } } out(\"inner=\", pick()); }\n\
jump wo go with(pick() -> x);\n\
\n\
cell wo;\n\
receive(x);\n\
out(\"outer len=\", x.len());\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_fn_no_leak_outer_edge");
    assert_eq!(code, 0, "块外那条边仍由顶层的 String 签名代言（实际 {code}）；诊断:\n{text}");
    let exe = tmp_dir().join("block_fn_no_leak_outer_edge.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        stdout.contains("inner= 7") && stdout.contains("outer len= 5"),
        "块内那个 i64 只服务块内（打出 7），块外那条边是 String（\"outer\".len() = 5），实际 {stdout:?}"
    );
}

/// Cell **顶层**的 `fn` 写在引用点**之后**照样够得到块里那条边（样例 `s36`）：Rust 的 item 在
/// 函数体里是提升的，而可见片段链只带引用点**之前**的片段 ⇒ 这一格靠"本 Cell 顶层不看位置"
/// 那一级回落。两臂逐字相同（改前改后都退 **0**、都打出 `w got= 7`），它钉的是
/// **别把那一级回落顺手删掉**（删了就是把今天编得过的程序打回"要求注解" = 非加性）。
#[test]
fn a_cell_level_fn_declared_after_the_block_still_serves_the_edge() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { jump w go with(helper() -> x); }\n\
extern rust{ fn helper() -> i64 { 7 } };\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "cell_fn_after_block");
    assert_eq!(code, 0, "顶层 fn 在函数体里提升，写在引用点之后也可见（实际 {code}）；诊断:\n{text}");
    let exe = tmp_dir().join("cell_fn_after_block.exe");
    let output = std::process::Command::new(&exe).output().expect("应该能执行生成的可执行文件");
    assert!(output.status.success(), "产物运行失败");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "w got= 7");
}

/// 签名认不出就照旧"要求注解"（条目验收 ③，样例 `s34`）：带泛型参数表的 `fn pick<T>(..)`
/// 今天就不解析（`<` 的配平要懂 Rust 语法才靠得住），块内那一份是**同一个姿态** ——
/// 停在 rscel 自己那句诊断上，**不含** rustc 的 `E0425`，也不拿 `T` 或实参字面类型去猜。
#[test]
fn an_unparsable_block_fn_signature_still_demands_an_annotation() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
if n > 0 { extern rust{ fn pick<T>(v: T) -> T { v } } jump w go with(pick(7i64) -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_fn_unparsable_sig");
    assert_eq!(code, 2, "认不出的签名不登记 ⇒ 停在要求注解（实际 {code}）；诊断:\n{text}");
    assert!(
        text.contains("无法确定类型") && text.contains("receive 键 `x`"),
        "要停在 D2 那句\"要求注解\"上并点名缺的键，实际:\n{text}"
    );
    assert!(
        !text.contains("E0425"),
        "不该把\"这个名字在那一处不存在\"甩给 rustc 去说，实际:\n{text}"
    );
}

/// 内层那一处**自己**歧义（同一块里两个同名 `fn` 带不同返回类型）时，不许回落到 Cell 顶层那个
/// 同名 `fn` 去答：调用点指向的是内层声明，它认不出就是认不出（D2 的红线）。外层那个 `i64`
/// 在生成物里被内层遮蔽 ⇒ 拿它当答案就是猜，而猜错会静默改语义（`i64` ↔ `String`）。
#[test]
fn an_ambiguous_block_fn_demands_an_annotation_instead_of_the_outer_one() {
    let src = "entry main;\n\
\n\
cell main;\n\
receive();\n\
let n = 3i64;\n\
extern rust{ fn dup() -> i64 { 0 } };\n\
if n > 0 { extern rust{ fn dup() -> String { String::new() } fn dup() -> bool { true } } jump w go with(dup() -> x); }\n\
exit go with();\n\
\n\
cell w;\n\
receive(x);\n\
out(\"w got=\", x);\n\
exit go with();\n\
";
    let (code, text) = build_with_sink(src, "block_fn_ambiguous_inner");
    assert_eq!(code, 2, "内层歧义不回落外层 ⇒ 停在要求注解（实际 {code}）；诊断:\n{text}");
    assert!(
        text.contains("无法确定类型") && text.contains("receive 键 `x`"),
        "要停在 D2 那句\"要求注解\"上并点名缺的键，实际:\n{text}"
    );
}

// ---------------------------------------------------- P1-28：入边类型冲突 RSC-E054

/// `docs/05` P1-28 的复现形状（与 `target/scratch/batch-p127c/samples/s07_two_blocks_other_type.rscel`
/// 同一份，只是这里内联进测试）：两个 §3.5.2 块各绑一个同名 `v`、类型不同，两条边都写 `-> x`。
///
/// 改前实测（2026-10-17，两臂逐字读数记在 `docs/05` P1-28）：`check OK: 2 cells, 0 errors` 退 **0**，
/// `build` 退 **2** 报 `RSC-E900 … error[E0308]: mismatched types`，而 `.rs` / `.map.json`
/// 两件产物已经落盘 —— 用户拿到的位置映射回来是 `cell main @ 8:10`（那一行的**开头**，
/// 不是那条实参），既没说是哪个键、也没说两侧各是什么类型。
const E054_SRC: &str = r#"entry main;

cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v = 7i64; jump w go with(v -> x); }
if m > 0 { let v = "s".to_string(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("w got=", x);
exit go with();
"#;

/// 用户路径验收：E054 是**前端**错误 ⇒ `check` 退 1、`build` 退 1 且三件产物一个不落。
#[test]
fn receive_type_conflict_is_caught_before_rustc() {
    let diag = rscel_cli::api::check_json(E054_SRC).to_compact();
    assert!(diag.contains("\"code\":54"), "应报 RSC-E054，实际: {diag}");
    assert!(diag.contains("互相矛盾"), "诊断要说清是两侧矛盾，实际: {diag}");
    assert!(diag.contains("i64") && diag.contains("String"), "两侧的类型都要点名，实际: {diag}");

    let file = write_tmp("e054_shape.rscel", E054_SRC);
    let out = tmp_dir().join("e054_shape.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    assert_eq!(run(&["rscel".into(), "check".into(), file.to_string_lossy().into_owned()]), 1);
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "E054 是前端错误（退出码 1），不该走到 rustc 那一步的 2");
    assert!(!rs.exists(), "E054 之后不得生成 .rs");
    assert!(!map.exists(), "E054 之后不得生成 .map.json");
    assert!(!out.exists(), "E054 之后不得生成可执行文件");
}

/// 诊断内容验收：位置落在**对不上的那一侧**（不是 `receive` 那一行，也不是那一行的行首），
/// 两侧各自的出身都点名，两个修法都给出。
#[test]
fn e054_names_the_losing_edge_both_origins_and_both_fixes() {
    let (code, text) = build_with_sink(E054_SRC, "e054_text");
    assert_eq!(code, 1, "{text}");
    let line = text.lines().find(|l| l.contains("RSC-E054")).expect("要有一条 E054");
    assert!(line.contains("cell `w` 的 receive 键 `x`"), "要点名目标 Cell 与键: {line}");
    assert!(line.contains("位置: cell main @ 8:"), "位置要落在第二条边那一行: {line}");
    assert!(line.contains("cell main @ 7:"), "赢的那一侧也要点名出身: {line}");
    assert!(line.contains("receive(x: <类型>)"), "修法一（写注解）没给: {line}");
    assert!(line.contains("as <基本类型>"), "修法二（`as` 消歧）没给: {line}");
    assert!(line.contains("E0308"), "要说清改前会撞的那条 rustc 码: {line}");
    assert!(!line.contains("无法确定类型"), "这不是 D2 那句『推不出』，别混: {line}");
}

/// P2-④ 的口径延伸到新码：`check` 与 `build` 对同一条 E054 必须**逐字同形**
/// （同一个 `diag_print::format_diags`，同一个 `check_all`）。
#[test]
fn e054_line_is_verbatim_identical_between_check_and_build() {
    let parsed = rscel_parser::parse_program(E054_SRC, 0);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let diags = rscel_cli::check_all(&parsed.program).diagnostics;
    // 位置段用的是 `cell main @ 行:列`（诊断带 cell 名），所以文件名不进这一行 ⇒
    // 这里给的 "t.rscel" 与 build 那边真实路径不同也不影响逐字比较。
    let want = rscel_cli::diag_print::format_diags("t.rscel", &diags);
    let e054 = want.iter().filter(|l| l.contains("RSC-E054")).collect::<Vec<_>>();
    assert_eq!(e054.len(), 1, "{want:?}");
    let (_, text) = build_with_sink(E054_SRC, "e054_verbatim");
    assert!(
        text.lines().any(|l| l == e054[0].as_str()),
        "build 输出的那一行与 check 的渲染必须逐字相同。\ncheck: {}\nbuild:\n{}",
        e054[0],
        text
    );
}

/// 四个入口同一批诊断：`graph` / `trace` 也走 `check_all`，所以它们的**退出码**同样前移到 1
/// （改前两条都是 0）。报告与步骤仍照常输出 —— 排障工具不该把结果藏起来。
#[test]
fn graph_and_trace_report_the_conflict_too() {
    let file = write_tmp("e054_graph.rscel", E054_SRC);
    let path = file.to_string_lossy().into_owned();
    assert_eq!(run(&["rscel".into(), "graph".into(), path.clone()]), 1, "graph 要按 §4.1 退 1");
    assert_eq!(run(&["rscel".into(), "trace".into(), path.clone()]), 1, "trace 要按 §4.1 退 1");
    // 报告本身照旧出（stdout，集成测试不捕获，只钉"没有因为新码提前返回 3"）。
    assert_eq!(run(&["rscel".into(), "graph".into(), path.clone(), "--mermaid".into()]), 1);
}

/// 闸门 ②（注解优先）：写了注解的键**不报** E054，两侧不符仍由 rustc 按注解去查 ——
/// 那条错误是"实参与形参不符"，位置也在实参上，比 E054 更准，不该被新码顶掉。
#[test]
fn annotated_key_leaves_the_mismatch_to_rustc() {
    let src = r#"entry main;

cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { jump w go with(7i64 -> x); }
if m > 0 { jump w go with("s".to_string() -> x); }
exit go with();

cell w;
receive(x: i64);
out("w got=", x);
exit go with();
"#;
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(!diag.contains("\"code\":54"), "写了注解就不是 E054 的格子: {diag}");
    let (code, text) = build_with_sink(src, "e054_annotated");
    assert_eq!(code, 2, "注解与实参不符仍由 rustc 说（退 2）；诊断:\n{text}");
    assert!(text.contains("RSC-E900") && text.contains("E0308"), "{text}");
    assert!(!text.contains("RSC-E054"), "{text}");
}

/// 闸门 ①（同型不报）+ 端到端：两条边都是 `i64` 时照旧 build 成功并跑出结果。
#[test]
fn same_type_on_both_edges_builds_and_runs() {
    let src = r#"entry main;

cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { jump w go with(7i64 -> x); }
if m > 0 { let v = 8i64; jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("e054same=", x);
exit go with();
"#;
    let file = write_tmp("e054_same.rscel", src);
    let out = tmp_dir().join("e054_same.exe");
    assert_eq!(
        run(&["rscel".into(), "build".into(), file.to_string_lossy().into_owned(), "-o".into(), out.to_string_lossy().into_owned(), "--release".into()]),
        0,
        "两条边同型不该被新码拦下"
    );
    let stdout = String::from_utf8_lossy(&std::process::Command::new(&out).output().expect("应能执行").stdout).into_owned();
    assert!(stdout.contains("e054same=") && stdout.contains('7'), "{stdout:?}");
}

/// 可靠性闸门的**端到端**一面：`1 + items.len() + 0` 的真类型是 `usize`（字面量跟着 `usize` 走），
/// 与另一条边 `items.len()` 一致，rustc 编得过；而 D2 那条按运算符猜的规则会把它推成 `i64`。
/// 少了 `Resolve::Approx` 这一层，这个**合法**程序会被 E054 挡在门外（改前 build 退 0、
/// 改后退 1 = 倒退）。这里真跑 rustc + 真运行，所以它钉的是"没有误伤"这件事本身。
#[test]
fn usize_arithmetic_edge_is_not_accused() {
    let src = r#"entry main;

cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64, 3i64];
let n = 3i64;
let m = 4i64;
if n > 0 { jump w go with(items.len() -> x); }
if m > 0 { jump w go with(1 + items.len() + 0 -> x); }
exit go with();

cell w;
receive(x);
out("e054usize=", x);
exit go with();
"#;
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(!diag.contains("\"code\":54"), "近似证据不指控合法程序: {diag}");
    let file = write_tmp("e054_usize.rscel", src);
    let out = tmp_dir().join("e054_usize.exe");
    assert_eq!(
        run(&["rscel".into(), "build".into(), file.to_string_lossy().into_owned(), "-o".into(), out.to_string_lossy().into_owned(), "--release".into()]),
        0,
        "这一格必须编得过（真类型两侧都是 usize）"
    );
    let stdout = String::from_utf8_lossy(&std::process::Command::new(&out).output().expect("应能执行").stdout).into_owned();
    assert!(stdout.contains("e054usize=") && stdout.contains('3'), "{stdout:?}");
}

/// over 元素槽位那一路也要能被点名（§7.1 的等价展开真把集合元素发进那个空槽）。
#[test]
fn over_element_slot_conflict_is_reported() {
    let src = r#"entry main;

cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
jump b;

cell b;
receive();
jump w go with("s".to_string() -> x);

cell w;
receive(x);
out("w got=", x);
exit go with();
"#;
    // `main` 收尾用 `jump b;`（plain jump 就是转移式出口，§3.1）而不是 `exit go with();`：
    // 那样 `b` 才**可达**，不会混进一条 W001 —— 下面那句"只该有 E054 一条"的断言要的是
    // 干净样例，不是把计数放宽到 2（放宽等于把这道闸门拆了）。
    let (code, text) = build_with_sink(src, "e054_over");
    assert_eq!(code, 1, "{text}");
    assert_eq!(
        text.lines().filter(|l| l.contains("RSC-")).count(),
        1,
        "这一格只该有 E054 一条；混进别的前端错误就说明样例本身不干净: {text}"
    );
    let line = text.lines().find(|l| l.contains("RSC-E054")).expect("要有一条 E054");
    assert!(line.contains("over 集合"), "赢的那一侧是 over 元素槽位，出身要写明白: {line}");
    assert!(line.contains("`i64`") && line.contains("`String`"), "{line}");
}

/// 闸门 ③（`jump loop` 不是入边）的**端到端**一面：§9.2 的 loop 刷新的是**本 Cell** 的形参，
/// 不跨 Cell，所以它与别的 Cell 发来的实参之间谈不上"两条入边矛盾"。
///
/// 这一格里 loop 刷新的类型（`String`）与形参真类型（`i64`）确实对不上 —— 但那是"实参与形参
/// 不符"，归 rustc 管，位置也落在刷新那一条上（实测 `RSC-E900 … E0308 … cell w @ 10:10`），
/// 比 E054 更准。摘掉 `in_edges` 里 `j.kind == JumpKind::Loop` 那句跳过，这一格会从退 **2**
/// 变成退 **1** 并多出一条凭位置猜出来的 E054。
#[test]
fn loop_refresh_is_not_an_inbound_edge_end_to_end() {
    let src = r#"entry main;

cell main;
receive();
jump w go with(7i64 -> x);

cell w;
receive(x);
let c = 1i64;
if c > 0 { jump loop w go with("s".to_string() -> x); }
out("e054loop=", x);
exit go with();
"#;
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(!diag.contains("\"code\":54"), "loop 刷新不是入边，不该被算成矛盾: {diag}");
    let (code, text) = build_with_sink(src, "e054_loop");
    assert_eq!(code, 2, "刷新类型不符要停在 rustc 那一步（退出码 2），实际 {code}；诊断:\n{text}");
    assert!(
        text.contains("RSC-E900") && text.contains("E0308") && !text.contains("RSC-E054"),
        "该报的是实参与形参不符，不是入边矛盾: {text}"
    );
}

/// 类型文本的比较口径（[`rscel_gen::ty`] 里的 `norm_ty`）端到端：`Vec< i64 >` 与 `Vec<i64>`
/// 在 Rust 里逐字同义，注解由用户手写、空格随意 ⇒ 不算"两个类型"。
///
/// 这一格必须**编得过并跑出结果**：把 `norm_ty` 换成原样比较，两条边就被读成 `Vec< i64 >`
/// 与 `Vec<i64>` 两种类型，E054 会把一个合法程序挡在门外（退 1、三件产物一个不落）。
#[test]
fn type_spelled_with_spaces_is_one_type_end_to_end() {
    let src = r#"entry main;

cell main;
receive();
let c = 1i64;
let d = 2i64;
if c > 0 { let a: Vec<i64> = vec![1i64]; jump w go with(a -> x); }
if d > 0 { let b: Vec< i64 > = vec![2i64, 3i64]; jump w go with(b -> x); }
exit go with();

cell w;
receive(x);
out("e054spell=", x.len());
exit go with();
"#;
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(!diag.contains("\"code\":54"), "空白不构成两个类型: {diag}");
    let file = write_tmp("e054_spaces.rscel", src);
    let out = tmp_dir().join("e054_spaces.exe");
    assert_eq!(
        run(&["rscel".into(), "build".into(), file.to_string_lossy().into_owned(), "-o".into(), out.to_string_lossy().into_owned(), "--release".into()]),
        0,
        "两种写法是同一个类型，必须编得过"
    );
    let stdout = String::from_utf8_lossy(&std::process::Command::new(&out).output().expect("应能执行").stdout).into_owned();
    assert!(stdout.contains("e054spell="), "{stdout:?}");
}

/// 闸门 ④（多包键另有来源）的**端到端**一面：`g1.W1.A` 的类型由兄弟实例的输出契约定
/// （S4 late binding ⇒ `multi_pkg_types`），裸键入边说什么都不算矛盾。
///
/// "证据确实存在、只是这个键不看它"那一面由 `rscel-gen` 那条同名单元测试钉住
/// （`in_edges(..).len() == 2`）；这里钉的是用户看得见的那一面：`check` 退 **0**、无 E054。
/// 摘掉 `key.pkg.is_some()` 那句跳过，这一格会退 **1** 并报一条 `String` 与 `i64` 的假矛盾。
#[test]
fn multi_pkg_key_is_left_to_the_sibling_contract_end_to_end() {
    let src = r#"entry main;

cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
out("a=", a);
exit go with();

cell b;
receive();
jump main go with("s".to_string() -> A);

cell c;
receive();
jump main go with(7i64 -> A);

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(!diag.contains("\"code\":54"), "多包键归兄弟契约管: {diag}");
    let file = write_tmp("e054_multipkg.rscel", src);
    assert_eq!(
        run(&["rscel".into(), "check".into(), file.to_string_lossy().into_owned()]),
        0,
        "这一格只有两条 W001（b/c 不可达），没有 error"
    );
}

/// `winner` 必须是**生成物签名真的采用的那一侧**，不是源文本顺序里靠前的那一侧。
///
/// 这一格里 `cell a` 那条边写在前面，但它推得出 `String` 靠的是第二轮不动点（`a.v` 由 `cell c`
/// 喂进来）；`cell b` 的 `7i64` 第一轮就占住了槽位 ⇒ 签名是 `i64`，对不上的是 `a` 那一侧。
/// 诊断的 `位置:` 与"各侧"的先后都跟着这个判定走：把 `winner` 换成 `sides[0]`，
/// 这一行会反过来指控 `cell b`（那条**合法**的边），用户照它改就改错了地方。
#[test]
fn the_losing_edge_is_the_one_the_signature_does_not_use() {
    let src = r#"entry c;

cell a;
receive(v);
jump w go with(v -> x);

cell b;
receive();
jump w go with(7i64 -> x);

cell c;
receive();
jump a go with("s".to_string() -> v);

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
    let (code, text) = build_with_sink(src, "e054_winner");
    assert_eq!(code, 1, "{text}");
    let line = text.lines().find(|l| l.contains("RSC-E054")).expect("要有一条 E054");
    assert!(
        line.contains("`i64` ← cell b"),
        "签名采用的是 b 那一侧的 i64，它要排在\"各侧\"首位: {line}"
    );
    assert!(
        line.contains("位置: cell a @"),
        "位置要落在对不上的那一侧（a），不是源文本顺序靠前的那条边就算: {line}"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-24（2026-10-19）：§3.5.2 块语句里那条 `exit go with` 的键集，用户路径的两端。
// 改前实测（两臂二进制 `8fc17891cc…`，`target/scratch/p124/`）：正面那一格 `check` 退 **1**
// 报 `RSC-E044 … 子 Cell `w` 输出键集 = []`（合法程序被拒），把多包那一层去掉只看 `{ exit go with(9i64 -> v); }`
// 收尾那一格是 `check OK` 退 0 + `build` 退 **2**（rustc `E0560`）。
// ---------------------------------------------------------------------------

/// 正面：子 Cell 的出口只写在块里，父侧按多包 receive 读它 ⇒ 真 `rscel build` 编过、跑出 `got= 2`。
#[test]
fn a_keyed_exit_inside_a_block_builds_and_runs() {
    let src = "\
entry main;

cell main;
receive(g1.W1.v) as (got);
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
out(\"got=\", got);
exit go with();

cell w;
receive(x: i64);
let y = x + 1i64;
{ exit go with(y -> v); }
";
    let file = write_tmp("p124_block_exit.rscel", src);
    assert_eq!(
        run(&[
            "rscel".to_string(),
            "check".to_string(),
            file.to_string_lossy().into_owned()
        ]),
        0,
        "块里那条 exit 的键要进输出契约"
    );
    let out = tmp_dir().join("p124_block_exit.exe");
    assert_eq!(
        run(&[
            "rscel".to_string(),
            "build".to_string(),
            file.to_string_lossy().into_owned(),
            "-o".to_string(),
            out.to_string_lossy().into_owned(),
            "--release".to_string(),
        ]),
        0,
        "改前这一格走到 rustc 那一步退 2"
    );
    let output = std::process::Command::new(&out)
        .output()
        .expect("应该能执行生成的可执行文件");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("got= 2"), "实际 stdout: {stdout:?}");
}

/// 反面闸门（本批**没有**放宽的那一半）：块里那条带键 exit 不终止本 Cell，而它是唯一的出口 ⇒
/// 既有 E010 在契约期拦下，`build` 退 1（不是 rustc 那一步的 2），三件产物一个不落。
#[test]
fn a_non_terminating_block_exit_is_still_caught_at_contract_time() {
    let src = "\
entry main;

cell main;
receive();
let n = 1i64;
out(\"n=\", n);
if n > 0 { exit go with(9i64 -> v); }
";
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(
        diag.contains("\"code\":10"),
        "块里那条带键 exit 不终止本 Cell，而它是唯一的出口 ⇒ 既有 E010 负责闭合，实际: {diag}"
    );
    let file = write_tmp("p124_nonterminal_block_exit.rscel", src);
    let out = tmp_dir().join("p124_nonterminal_block_exit.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "E010 是前端错误（退 1），不该走到 rustc 那一步的 2");
    assert!(!rs.exists(), "E010 之后不得生成 .rs");
    assert!(!map.exists(), "E010 之后不得生成 .map.json");
    assert!(!out.exists(), "E010 之后不得生成可执行文件");
}

// ---------------------------------------------------------------------------
// `docs/05` P1-37（2026-10-19 批次裁定 ⇒ **RSC-E055**）：同一 Cell 内各条 `exit go with`
// 交回的键集必须相同。改前实测（同一份形状即 `target/scratch/p124/samples/s11_diff_keys_both.rscel`，
// 二进制 `target/p137/debug/rscel.exe`，2026-10-19）：`check OK: 1 cells, 0 errors` 退 **0**，
// `build` 退 **2** 报两条 rustc `error[E0063]: missing field`（6:10 缺 `w`、8:1 缺 `v`），
// 而 `.rs` / `.map.json` 已经落盘 —— 收费的是编译器，既没说这是语言错误、也没点名另一条出口。
// ---------------------------------------------------------------------------

/// 块里那条交 `v`、顶层那条交 `w`。这份夹具的行号与改前 rustc 反映射回来的那两个**逐字对齐**
/// （`cell main @ 6:10` / `@ 8:1`），所以下面按行的断言就是"改前那两条读数各自的位置回来了"。
const E055_SRC: &str = r#"entry main;

cell main;
receive();
let n = 1i64;
if n > 0 { exit go with(9i64 -> v); }
out("n=", n);
exit go with(7i64 -> w);
"#;

/// 用户路径验收：键集不一致是**前端**错误 ⇒ `check` 退 1、`build` 退 1 且三件产物一个不落
/// （改前是 `build` 退 2 + `.rs` / `.map.json` 落盘）。按 `docs/05` 文末那句实测姿势，
/// 这里不碰 `build_with_sink`：它第一步就把目标建成空文件，`!out.exists()` 那一断必然失真。
#[test]
fn exit_key_mismatch_is_caught_before_rustc() {
    let diag = rscel_cli::api::check_json(E055_SRC).to_compact();
    assert!(diag.contains("\"code\":55"), "应报 RSC-E055，实际: {diag}");
    assert!(diag.contains("键集不一致"), "要说清不一致的是键集，实际: {diag}");

    let file = write_tmp("p137_e055_shape.rscel", E055_SRC);
    let out = tmp_dir().join("p137_e055_shape.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    assert_eq!(
        run(&["rscel".into(), "check".into(), file.to_string_lossy().into_owned()]),
        1,
        "check 要退 1"
    );
    let code = run(&[
        "rscel".to_string(),
        "build".to_string(),
        file.to_string_lossy().into_owned(),
        "-o".to_string(),
        out.to_string_lossy().into_owned(),
    ]);
    assert_eq!(code, 1, "E055 是前端错误（退出码 1），不该走到 rustc 那一步的 2");
    assert!(!rs.exists(), "E055 之后不得生成 .rs");
    assert!(!map.exists(), "E055 之后不得生成 .map.json");
    assert!(!out.exists(), "E055 之后不得生成可执行文件");
}

/// **两条各发一条**、位置落在各自的 `exit` 那一行、缺的那个键点名是谁供的。
/// 合成一条就退化成"整个 Cell 报一次"，用户还得自己数哪一条出口少了键 —— 那是改前读数的形状。
#[test]
fn e055_reports_each_offending_exit_with_its_own_line() {
    let parsed = rscel_parser::parse_program(E055_SRC, 0);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let diags = rscel_cli::check_all(&parsed.program).diagnostics;
    let lines = rscel_cli::diag_print::format_diags("t.rscel", &diags);
    let hits: Vec<&String> = lines.iter().filter(|l| l.contains("RSC-E055")).collect();
    assert_eq!(hits.len(), 2, "两条出口各一条诊断，实际 {lines:?}");
    assert!(
        hits.iter().any(|l| l.contains("位置: cell main @ 6:") && l.contains("`w`") && l.contains("第 8 行")),
        "块里那条要说清缺 `w`、而 `w` 出自第 8 行: {hits:?}"
    );
    assert!(
        hits.iter().any(|l| l.contains("位置: cell main @ 8:") && l.contains("`v`") && l.contains("第 6 行")),
        "顶层那条要说清缺 `v`、而 `v` 出自第 6 行: {hits:?}"
    );
    assert!(hits.iter().all(|l| l.contains("并集")), "要说清字段表按并集生成: {hits:?}");
    assert!(hits.iter().all(|l| l.contains("die")), "改法里要给 `die;` 那一支: {hits:?}");
}

/// P2-④ 的口径延伸到新码：五个入口同一批诊断 ⇒ `graph` / `trace` 也按 §4.1 退 1。
#[test]
fn graph_and_trace_report_the_key_mismatch_too() {
    let file = write_tmp("p137_e055_graph.rscel", E055_SRC);
    let path = file.to_string_lossy().into_owned();
    assert_eq!(run(&["rscel".into(), "graph".into(), path.clone()]), 1, "graph 要按 §4.1 退 1");
    assert_eq!(run(&["rscel".into(), "trace".into(), path.clone()]), 1, "trace 要按 §4.1 退 1");
    assert_eq!(run(&["rscel".into(), "graph".into(), path, "--mermaid".into()]), 1);
}

/// 反面闸门（CLI 这一路的）：键集相同就是合法程序 ⇒ 三件产物照落、`check` 退 0、跑得出结果。
/// 少了这一格，新判据就成了"一个 Cell 只许有一条出口"，而 P1-24 刚把这一族放行。
#[test]
fn uniform_exit_keys_still_build_and_run() {
    let src = r#"entry main;

cell main;
receive();
let n = 1i64;
if n > 0 { exit go with(9i64 -> v); }
out("n=", n);
exit go with(7i64 -> v);
"#;
    let diag = rscel_cli::api::check_json(src).to_compact();
    assert!(
        !diag.contains("\"code\":55"),
        "键集相同的两条出口不许被新码收回去（那是 P1-24 刚放行那一族），实际: {diag}"
    );
    let file = write_tmp("p137_e055_ok.rscel", src);
    let out = tmp_dir().join("p137_e055_ok.exe");
    let rs = out.with_extension("rs");
    let map = out.with_extension("map.json");
    for stale in [&out, &rs, &map] {
        let _ = std::fs::remove_file(stale);
    }
    assert_eq!(
        run(&["rscel".into(), "check".into(), file.to_string_lossy().into_owned()]),
        0,
        "合法程序的 check 要退 0"
    );
    assert_eq!(
        run(&[
            "rscel".to_string(),
            "build".to_string(),
            file.to_string_lossy().into_owned(),
            "-o".to_string(),
            out.to_string_lossy().into_owned(),
        ]),
        0,
        "键集相同的两条出口要能编（改前也能编，这一格钉的是新码不许误伤）"
    );
    assert!(out.exists(), "合法程序的 exe 要照常落盘");
}

// ---------------------------------------------------------------------------
// `docs/05` P1-38 ②（2026-10-19 批次裁定）：`rscel trace` 那句「本实例无返回包」改读
// E010 那同一张表。①（`terminal` 那一列）的**用户面不在这里** —— 2026-10-19 实测：
// `rscel graph` 打的是 §16.4 文本报告（`入口: …` + `⇩/⇧` 两列），里面从来没有 `terminal`
// 那一列，标签只经 `POST /api/graph` 的 JSON 出给编辑器 ⇒ ① 的用户面测试在
// `editor_test::graph_endpoint_labels_the_exit_held_by_a_headless_block`。

#[test]
fn trace_stops_claiming_no_return_packet_for_an_exit_inside_a_block() {
    let blk = r#"
entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
{ exit go with(y -> v); }
"#;
    let file = write_tmp("p138_block_tail.rscel", blk);
    let (code, trace_out) = trace_process(&file, &[]);
    assert_eq!(code, 0, "同一份程序的 trace 要退 0，实际:\n{trace_out}");
    assert!(
        trace_out.contains("exit go with(y -> v)"),
        "正面那一格必须先真画出块里那条出口（否则下面那句断言是空的），实际:\n{trace_out}"
    );
    assert!(
        !trace_out.contains("无返回包"),
        "trace 不许一边画出带 `v` 的 Exit step、一边说本实例无返回包，实际:\n{trace_out}"
    );

    // 反面闸门：`out` 收尾那一格照旧发那条 note —— 撤除本批那一把刀时红点落在这里的方向上。
    let open = blk.replace("{ exit go with(y -> v); }", "out(y);");
    let file2 = write_tmp("p138_open_tail.rscel", &open);
    let (code, trace_out) = trace_process(&file2, &[]);
    assert_eq!(code, 1, "未收敛要按 §4.1 退 1");
    assert!(
        trace_out.contains("无返回包"),
        "out 收尾那一格 trace 照旧，实际:\n{trace_out}"
    );
}

/// `docs/05` **P1-40**（2026-10-19 批次裁定）：末尾那条**不终止本实例**的 `jump and` 在两个
/// 用户面上一起改口 —— `check` 从退 **0** 变退 **1**（E010），`trace` 从那句「本实例无返回包」
/// **不发**变成**发**；图上那一列（只经 `POST /api/graph` 出给编辑器）由
/// `editor_test::graph_endpoint_labels_a_non_terminating_jump_tail_as_fallthrough` 钉。
///
/// 反面闸门在同一条测试里：`jump and` 之后写了 `jump sync` + `exit` 的合法形状两臂逐字相同
/// （`check` 退 **0**、trace 里没有那条 note）⇒ 这一收紧只收费「真的没有出口」的程序。
#[test]
fn jump_and_at_tail_is_charged_on_check_and_trace_faces() {
    let open = r#"
entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
jump and main go with(y -> v) group g;
"#;
    let closed = r#"
entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
jump and main go with(y -> v) group g;
jump sync g;
exit go with();
"#;
    for (name, src, want_check, want_note) in [
        ("p140_and_open.rscel", open, 1, true),
        ("p140_and_closed.rscel", closed, 0, false),
    ] {
        let file = write_tmp(name, src);
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_rscel"))
            .arg("check")
            .arg(&file)
            .output()
            .expect("跑 rscel check");
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let code = out.status.code().unwrap_or(-1);
        assert_eq!(code, want_check, "`check` 退码，实际 stderr:\n{stderr}");
        assert_eq!(
            stderr.contains("RSC-E010"),
            want_check == 1,
            "退 1 那一格必须由 E010 收费，实际:\n{stderr}"
        );
        if want_check == 1 {
            assert!(
                stderr.contains(
                    "分支可达但未收敛（末尾语句：jump and，非出口；走到 Cell body 末尾）"
                ),
                "真实 CLI 必须把非出口尾句的形状说清楚，实际:\n{stderr}"
            );
        }

        let (tcode, trace_out) = trace_process(&file, &[]);
        assert_eq!(tcode, want_check, "trace 与 check 同判，实际:\n{trace_out}");
        assert_eq!(
            trace_out.contains("无返回包"),
            want_note,
            "note 的方向要和 check 一致（尾句 `{name}`），实际:\n{trace_out}"
        );
    }
}

