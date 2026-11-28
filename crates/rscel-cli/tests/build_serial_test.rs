//! P2-⑩：同一会话的两个并发 `/api/build` 不许看到**对方那份源**。
//!
//! ## 这一条测的是哪一格
//!
//! `serve.rs` 每连接一条线程 ⇒ 请求**是**并发处理的；而 P2-③a 把产物名固定成
//! `{prefix}-last` 之后，同一会话的两次构建共用同一套中间文件
//! （`.rscel` / `.rs` / `.map.json` / `.exe` / `.pdb`）。`build_json` 的流水线是
//! 「写 `{stem}.rscel` → 把它**读回来**再 parse」，所以 B 的写落在 A 的读之前时，
//! A 编译并运行的是 **B 的程序**，返回给 A 的 `stdout` 是 B 的结果 —— 两边都退 0，
//! 前端界面一切正常。维护者 2026-10-13 裁定的正是这一档：它是本仓库唯一一处
//! 「返回错误的结果而不报错」，所以判据只能取**内容**，不能取退出码
//! （P2-⑨ 的换名重试会把 linker 那一档救成退 0，见 docs/05 P2-⑩ 的 2026-10-12 实测）。
//!
//! ## 台子（沿用 docs/05 P2-⑩ 正文那套，固化成常驻回归测试）
//!
//! 同一个 `Session`，两个线程各提交**只差一个常量**的源（`6 -> x` / `7 -> x`），
//! 先各发一枚「就位」再各收一枚「起跑」，把两次构建挤进同一时刻，然后逐线程核对
//! 拿到的 `stdout` 是不是自己那份。
//!
//! **为什么握手不写 `Barrier`**：`Barrier::wait` 没有稳定版的超时接口
//! （`wait_timeout` 到今天仍是 unstable，MSRV 1.75 用不了），而某个线程在到达屏障前
//! panic 时，`wait` 会把另一个线程连同整个测试进程一起挂死 —— 正是 docs/05 P2-⑪
//! 那条「绝不写没有兜底的等」。`mpsc::recv_timeout` 是稳定 API，超时就是带名字的失败。
//!
//! ## 撤除实验（这条不是摆设的证据，实测数字记在 docs/05 P2-⑩）
//!
//! 没加会话串行锁时：多轮里有相当比例的轮次**至少一侧**拿到对方的结果
//! （登记台子实测 10/32 线程 = 31%）；加锁之后同一台子逐轮全绿。
//! 跑法：`cargo test -p rscel-cli --test build_serial_test`。

use rscel_cli::api::{build_json, Session};
use rscel_cli::json::Json;
use rscel_cli::BuildMode;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 每轮的会话数固定为 2 个线程；轮数取 6 是「撤除实验能稳定红」与门禁时长的折中，
/// 数字来自 docs/05 P2-⑩ 登记的那次实测（每线程 31% ⇒ 单轮至少一侧 ≈ 52%，
/// 6 轮全漏的概率 ≈ 1.2%）。
const ROUNDS: usize = 6;
/// 「就位」握手的最长等待：线程创建 + 一次 `build_json` 调用前的准备工作，正常是毫秒级。
const READY_WAIT: Duration = Duration::from_secs(30);
/// 单次构建的最长等待：真 rustc（Debug）实测 0.2–0.7 s，这里给满载机器留余量。
const BUILD_WAIT: Duration = Duration::from_secs(180);
/// 拿到两份结果之后再收尸的上限；等不到就是那条线程被系统卡住，直接判红。
const JOIN_WAIT: Duration = Duration::from_secs(240);

/// 一次构建返回里我们关心的四个字段。
struct Outcome {
    value: i64,
    exit: i64,
    stdout: String,
    stderr: String,
    exe: String,
}

impl Outcome {
    /// 供断言失败时端出来的全貌（串内容只有把**两侧**都印出来才看得出是谁串了谁）。
    fn report(&self) -> String {
        format!(
            "[提交 {}] exit={} exe={} stdout={:?}\nstderr:\n{}\n",
            self.value, self.exit, self.exe, self.stdout, self.stderr
        )
    }
}

/// 只差一个常量的两份源：运行结果分别是 `edited= 6 ` 与 `edited= 7 `。
fn source(value: i64) -> String {
    format!(
        "cell main;\nreceive();\njump a go with({value} -> x);\n\ncell a;\nreceive(x);\nout(\"edited=\", x);\nexit go with();\n"
    )
}

/// 起跑一条构建线程：发完「就位」就等「起跑」，收到后立刻调 `build_json`。
///
/// `go` 用裸 `recv()` 而不是 `recv_timeout`，因为它**不是**没有兜底的等：发送端是
/// 主线程那轮 `run_round` 的局部变量，主线程要么把两个信号都发出去（正常路径），
/// 要么在 `recv_timeout` 上 panic 并展开栈 —— 展开时 `go6_tx`/`go7_tx` 一起 drop，
/// 这里的 `recv()` 立刻返回 `Err`，线程自己收尾。两条路都不会留下挂住的线程。
fn spawn_builder(
    session: Arc<Session>,
    value: i64,
    ready: Sender<()>,
    go: Receiver<()>,
    done: Sender<Outcome>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let _ = ready.send(());
        if go.recv().is_ok() {
            let r = build_json(&source(value), BuildMode::Debug, &session);
            let _ = done.send(Outcome {
                value,
                exit: int_field(&r, "exit").unwrap_or(-1),
                stdout: str_field(&r, "stdout").unwrap_or_default(),
                stderr: str_field(&r, "stderr").unwrap_or_default(),
                exe: str_field(&r, "exePath").unwrap_or_default(),
            });
        }
    })
}

#[test]
fn concurrent_builds_in_one_session_never_see_the_others_source() {
    for round in 1..=ROUNDS {
        // 每轮新建一个 Session（= 新开的编辑器会话）：稳定名位置空着，
        // 两个线程的探针才会都判「能覆盖」，从而都选中同一个 `{prefix}-last` ——
        // 这正是 docs/05 P2-⑩ 记的那一格的起点。
        let (six, seven) = run_round(new_session(round));
        check_pair(&six, &seven, round);
    }
}

/// 一轮：同一个会话，两个线程同时各构建一份源。
fn run_round(session: Arc<Session>) -> (Outcome, Outcome) {
    let (ready_tx, ready_rx) = channel::<()>();
    let (go6_tx, go6_rx) = channel::<()>();
    let (go7_tx, go7_rx) = channel::<()>();
    let (out6_tx, out6_rx) = channel::<Outcome>();
    let (out7_tx, out7_rx) = channel::<Outcome>();

    let handles = vec![
        spawn_builder(Arc::clone(&session), 6, ready_tx.clone(), go6_rx, out6_tx),
        spawn_builder(Arc::clone(&session), 7, ready_tx, go7_rx, out7_tx),
    ];

    for _ in 0..2 {
        ready_rx
            .recv_timeout(READY_WAIT)
            .expect("两条构建线程都该在 30 s 内就位；超时说明线程压根没起来");
    }
    // 两个起跑信号背靠背发出，让两次构建真的重叠。
    let _ = go6_tx.send(());
    let _ = go7_tx.send(());

    let six = recv_build(out6_rx, 6);
    let seven = recv_build(out7_rx, 7);
    for h in handles {
        join_with_budget(h);
    }
    (six, seven)
}

fn recv_build(rx: Receiver<Outcome>, value: i64) -> Outcome {
    match rx.recv_timeout(BUILD_WAIT) {
        Ok(o) => o,
        Err(e) => panic!("提交 {value} 的那次构建没在 {BUILD_WAIT:?} 内返回: {e}"),
    }
}

/// `JoinHandle` 没有带超时的 join ⇒ 自己轮 `is_finished`，等不到就带着名字失败。
fn join_with_budget(h: JoinHandle<()>) {
    let deadline = Instant::now() + JOIN_WAIT;
    while !h.is_finished() {
        if Instant::now() >= deadline {
            panic!("构建线程在 {JOIN_WAIT:?} 后仍未退出");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = h.join();
}

/// 逐线程核对内容：谁提交的源，`stdout` 就必须是谁的那一份。
fn check_pair(six: &Outcome, seven: &Outcome, round: usize) {
    for o in [six, seven] {
        assert_eq!(o.exit, 0, "第 {round} 轮：构建本身必须成功，否则内容判据无从谈起:\n{}", o.report());
    }
    assert!(
        six.stdout.contains("edited= 6") && !six.stdout.contains("edited= 7"),
        "第 {round} 轮：提交 6 的一侧拿到的不是自己那份。\n{}\n{}",
        six.report(),
        seven.report()
    );
    assert!(
        seven.stdout.contains("edited= 7") && !seven.stdout.contains("edited= 6"),
        "第 {round} 轮：提交 7 的一侧拿到的不是自己那份。\n{}\n{}",
        six.report(),
        seven.report()
    );
}

/// 新建一个会话，产物目录是独立的临时目录（名字带 pid + 纳秒 + 轮次，测试之间不抢）。
fn new_session(round: usize) -> Arc<Session> {
    let mut dir = std::env::temp_dir();
    dir.push(format!("rscel-build-serial-{}-{}-{}", std::process::id(), nanos(), round));
    std::fs::create_dir_all(&dir).expect("临时产物目录必须能建");
    Arc::new(Session::new(None, Some(dir)).expect("会话必须能建起来"))
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

fn str_field(json: &Json, name: &str) -> Option<String> {
    let Json::Obj(fields) = json else { return None };
    fields.iter().find(|(k, _)| k == name).and_then(|(_, v)| match v {
        Json::Str(s) => Some(s.clone()),
        _ => None,
    })
}

fn int_field(json: &Json, name: &str) -> Option<i64> {
    let Json::Obj(fields) = json else { return None };
    fields.iter().find(|(k, _)| k == name).and_then(|(_, v)| match v {
        Json::Int(i) => Some(*i),
        _ => None,
    })
}
