//! `rscel edit` 后端的集成测试：**真发 TCP 请求**，不打桩。
//!
//! 为什么必须走真 socket：这个后端的全部风险都在传输层 —— 头没读完、
//! Content-Length 对不上（前端 fetch 会永久挂住）、畸形请求把线程 panic 掉、
//! 保存路径越界。这些用「直接调 api::check_json」一个都测不到。
//!
//! 三件事是硬的：
//! 1. 端口用 `127.0.0.1:0` 让内核分配，测试之间不抢 8421；
//! 2. 每个连接都设 `set_read_timeout`，服务侧也有 `READ_TIMEOUT` ——
//!    **任何一条断言失败都只会让测试超时失败，不会永久阻塞**；
//! 3. `Server` 在测试结束时 drop（置停止标志），accept 线程随进程退出，
//!    不留后台进程。

use rscel_cli::json::form_encode;
use rscel_cli::serve::{EditOptions, Server};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 客户端读超时：服务侧是 15 s，这里给 10 s —— 真挂住时测试报告里能看到是客户端等爆的。
const CLIENT_TIMEOUT: Duration = Duration::from_secs(10);
/// `/api/build` 专用的读超时：这个端点会真的起一次 rustc，10 s 装不下。
///
/// 本机实测（2026-10-14）：最小程序 release 4.2–6.1 s；带 `jump and` 组的那份
/// release **20.2–25.1 s**、同一份 debug 9.9 s（并行跑测试时还要更慢）。服务侧
/// 没有整请求预算 —— `serve.rs` 的 15 s 只约束**读请求**，响应写多久都不管，
/// 所以这里的上限纯粹是客户端的耐心。
const BUILD_CLIENT_TIMEOUT: Duration = Duration::from_secs(40);

fn client_timeout_for(path: &str) -> Duration {
    if path == "/api/build" {
        BUILD_CLIENT_TIMEOUT
    } else {
        CLIENT_TIMEOUT
    }
}
/// 等 interim 的总预算： interim 是服务端在读体**之前**写出来的，正常路径几毫秒就到；
/// 3 s 是给满载机器的余量，也是"这条红了不用等服务侧 15 s 超时"的理由。
const INTERIM_WAIT: Duration = Duration::from_secs(3);
/// 等 interim 时的单次读超时（轮询步长，总预算由 [`INTERIM_WAIT`] 管）。
const INTERIM_POLL: Duration = Duration::from_millis(200);

struct Reply {
    status: u16,
    headers: String,
    body: String,
    /// 最终响应**之前**收到的 interim（1xx）状态行，通常为空。
    ///
    /// 单独留一个字段而不是让它混在 `headers` 里：`Expect: 100-continue` 那条正例要断言
    /// 它存在、两条反例要断言它**不**存在，而下面「Content-Length 必须等于正文字节数」
    /// 这个统一判据只对最终响应成立 —— 1xx 按 RFC 9110 不许带 Content-Length。
    interim: Vec<String>,
}

/// 起一个绑在临时端口上的服务，保存根目录指向一个独立临时目录。
fn start_server(file: Option<PathBuf>) -> Server {
    let workdir = std::env::temp_dir().join(format!(
        "rscel-edit-test-workdir-{}-{}",
        std::process::id(),
        nanos()
    ));
    std::fs::create_dir_all(&workdir).expect("临时工作目录必须能建");
    let server = Server::start(&EditOptions { file, port: 0, workdir: Some(workdir) })
        .expect("127.0.0.1:0 绑定必须成功");
    // 端口 0 让内核分配；读回真实端口，测试才能连上来。
    assert_eq!(server.addr().ip().to_string(), "127.0.0.1", "只能绑回环，不能绑 0.0.0.0");
    server
}

fn nanos() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

/// 发一个请求并读满响应（`Connection: close` + 服务侧 shutdown(Write) 保证会结束）。
fn send(addr: SocketAddr, raw: &[u8]) -> Reply {
    send_with_timeout(addr, raw, CLIENT_TIMEOUT)
}

/// 同 [`send`]，只是自己指定读超时（`/api/build` 要等一次真 rustc）。
fn send_with_timeout(addr: SocketAddr, raw: &[u8], timeout: Duration) -> Reply {
    let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
    stream.set_read_timeout(Some(timeout)).unwrap();
    stream.set_write_timeout(Some(timeout)).unwrap();
    stream.write_all(raw).expect("写请求必须成功");
    stream.flush().unwrap();
    read_reply(&mut stream)
}

/// 从**已经连上**的流里读满一个响应并解析。
///
/// 单独拆出来是给「头部先发、body 隔一会儿才到」与「先收 interim 再发 body」两条用例用的：
/// 它们都要自己控制写的时机，但解析与断言（尤其是「Content-Length 必须等于正文字节数」）
/// 必须和 `send` 同一套，否则同一份响应两条路径读出两个结论。
fn read_reply(stream: &mut TcpStream) -> Reply {
    let mut buf = Vec::new();
    // read_to_end：服务写完就 shutdown(SHUTDOWN_WRITE)，所以这里必然结束。
    stream.read_to_end(&mut buf).expect("读响应必须成功（超时会 panic 而不是永久阻塞）");
    parse_reply(&buf)
}

/// 把一整条连接的响应字节解析成一个最终响应，顺带收集 interim（1xx）。
///
/// 拆成纯函数是因为「先收 interim 才发 body」那条用例手里是**两段**读到的字节
/// （interim 在发体之前就到了），必须能与 `send` 路径共用同一套判据。
fn parse_reply(buf: &[u8]) -> Reply {
    let text = String::from_utf8_lossy(buf).into_owned();
    let mut interim: Vec<String> = Vec::new();
    let mut rest = text;
    let (head, body) = loop {
        let split = rest.find("\r\n\r\n").unwrap_or_else(|| panic!("响应必须有头部与正文的分隔空行（已收到 interim: {interim:?}）"));
        let head = rest[..split].to_string();
        let status_line = head.lines().next().unwrap_or("").to_string();
        let status = status_code(&status_line);
        if !(100..200).contains(&status) {
            break (head, rest[split + 4..].to_string());
        }
        interim.push(status_line);
        rest = rest[split + 4..].to_string();
    };
    let status_line = head.lines().next().unwrap_or("").to_string();
    let status = status_code(&status_line);

    // **每个响应都必须带 Content-Length，且与正文字节数一致**：
    // 少了它前端 fetch 会一直挂着；对不上它会读到半个 JSON。
    let declared: usize = body_len_declared(&head).unwrap_or_else(|| panic!("响应缺少 Content-Length:\n{head}"));
    assert_eq!(declared, body.len(), "Content-Length 必须等于正文字节数（响应头:\n{head}）");
    Reply { status, headers: head, body, interim }
}

/// 从状态行取状态码；取不到就点名是哪一行。
fn status_code(status_line: &str) -> u16 {
    status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_else(|| panic!("状态行没有状态码: {status_line:?}"))
        .parse()
        .unwrap_or_else(|_| panic!("状态码不是数字: {status_line:?}"))
}

fn body_len_declared(head: &str) -> Option<usize> {
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                return v.trim().parse().ok();
            }
        }
    }
    None
}

fn get(addr: SocketAddr, path: &str) -> Reply {
    send(addr, format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes())
}

/// 把 pairs 编成 `application/x-www-form-urlencoded` 的请求体串。
/// 拆出来是因为「晚到 body」那条用例要**先只发头部**，body 长度必须与后面真的发出去的
/// 那一串逐字相等，不能靠两处各编一遍。
fn form_request_body(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v))).collect::<Vec<_>>().join("&")
}

fn post_form(addr: SocketAddr, path: &str, pairs: &[(&str, &str)]) -> Reply {
    let raw = form_request(path, &form_request_body(pairs), &[]);
    send_with_timeout(addr, raw.as_bytes(), client_timeout_for(path))
}

/// 带额外请求头的表单 POST（专门用来发跨站 `Origin` / 非回环 `Host`）。
fn post_form_with_headers(addr: SocketAddr, path: &str, pairs: &[(&str, &str)], extra: &[(&str, &str)]) -> Reply {
    let body: String = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let raw = form_request(path, &body, extra);
    send(addr, raw.as_bytes())
}

/// 组装一条**合法形状**的表单请求：`extra` 里的头**替换**同名默认头
/// （测试要发的正是「除了这一处，其它都与真实客户端一致」的形状）。
fn form_request(path: &str, body: &str, extra: &[(&str, &str)]) -> String {
    let mut headers: Vec<(String, String)> = vec![
        ("Host".to_string(), "127.0.0.1".to_string()),
        ("Content-Type".to_string(), "application/x-www-form-urlencoded".to_string()),
    ];
    for (k, v) in extra {
        match headers.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(k)) {
            Some(slot) => slot.1 = v.to_string(),
            None => headers.push((k.to_string(), v.to_string())),
        }
    }
    let mut raw = format!("POST {path} HTTP/1.1");
    for (k, v) in headers {
        raw.push_str(&format!("\r\n{k}: {v}"));
    }
    raw.push_str(&format!("\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()));
    raw
}

const LEGAL: &str = r#"entry main;

cell main;
receive();
jump and worker over [1, 2] group g1;
jump sync g1;
out("ok");
exit go with();

cell worker;
receive(x: i64);
exit go with(x * 2 -> d);
"#;

const ILLEGAL: &str = r#"cell main;
receive();
jump ghost go with(1 -> x);
"#;

/// 带多包 receive 的并行样例（附录 A.2 的形状）—— graph / trace 两条断言
/// 要看的 group 槽位、包限定键、sync 解包只有这种程序才有。
const CONCURRENT: &str = r#"entry main;

cell main;
receive(g1.W1.d, g1.W2.d) as (a, b);
jump and worker over [1, 2] group g1;
jump sync g1;
out("total=", a + b);
exit go with();

cell worker;
receive(x: i64);
exit go with(x * 2 -> d);
"#;

// ---------------------------------------------------------------- 页面与初始文档

#[test]
fn get_root_serves_the_editor_page() {
    let server = start_server(None);
    let r = get(server.addr(), "/");
    assert_eq!(r.status, 200);
    assert!(r.headers.to_ascii_lowercase().contains("text/html"), "{:?}", r.headers);
    assert!(r.body.contains("rscel"), "页面正文必须真的是那个编辑器");
    assert!(r.body.contains("/api/check"), "页面里应当能看到它调的端点");
    server.stop();
}

#[test]
fn initial_endpoint_returns_started_file_or_builtin_sample() {
    let dir = std::env::temp_dir().join(format!("rscel-edit-test-doc-{}", nanos()));
    std::fs::create_dir_all(&dir).unwrap();
    let doc = dir.join("given.rscel");
    std::fs::write(&doc, LEGAL).unwrap();

    let server = start_server(Some(doc.clone()));
    let r = get(server.addr(), "/api/initial");
    assert_eq!(r.status, 200);
    assert!(r.body.contains("given.rscel"), "{body}", body = &r.body[..r.body.len().min(400)]);
    assert!(r.body.contains("jump and worker"), "source 必须是启动文件的内容");

    let bare = start_server(None);
    let r2 = get(bare.addr(), "/api/initial");
    assert!(r2.body.contains("\"file\": null"), "{}", r2.body);
    assert!(r2.body.contains("cell fact"), "没带文件时要给内置样例");
    server.stop();
    bare.stop();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- /api/check

#[test]
fn check_endpoint_returns_zero_errors_for_legal_program() {
    let server = start_server(None);
    let r = post_form(server.addr(), "/api/check", &[("source", LEGAL)]);
    assert_eq!(r.status, 200);
    assert!(r.body.contains("\"errors\": 0"), "{}", r.body);
    assert!(r.body.contains("\"warnings\": 0"), "{}", r.body);
    assert!(r.body.contains("\"cells\": 2"), "{}", r.body);
    assert!(r.body.contains("\"diagnostics\": []"), "{}", r.body);
    server.stop();
}

#[test]
fn check_endpoint_reports_error_code_and_dsl_line_not_rust_line() {
    let server = start_server(None);
    let r = post_form(server.addr(), "/api/check", &[("source", ILLEGAL)]);
    assert_eq!(r.status, 200, "诊断本身不是 HTTP 错误");
    assert!(r.body.contains("\"errors\": 1"), "{}", r.body);
    assert!(r.body.contains("ghost"), "诊断要说清是哪个目标：{}", r.body);
    assert!(r.body.contains("\"severity\": \"error\""), "{}", r.body);
    // E0xx：数字码（前端渲染成 RSC-E0NN），必须在附录 B / §6 扩展的区间里。
    let code = extract_number(&r.body, "code").expect("诊断里必须有 code 字段");
    assert!((10..=90).contains(&code), "RSC-E{code:03} 不在已知码表里：{}", r.body);
    // **行列必须是 DSL 行列**：`jump ghost` 在源文件第 3 行。
    let line = extract_number(&r.body, "line").expect("诊断里必须有 line 字段");
    assert_eq!(line, 3, "必须报 DSL 的行号（生成 Rust 的行号对用户无意义）：{}", r.body);
    let col = extract_number(&r.body, "col").expect("诊断里必须有 col 字段");
    assert_eq!(col, 1, "列也要是 DSL 的列：{}", r.body);
    server.stop();
}

fn extract_number(body: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\": ");
    let at = body.find(&pat)? + pat.len();
    let rest = body[at..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

// ---------------------------------------------------------------- /api/graph

#[test]
fn graph_endpoint_nodes_equal_cell_count_and_edges_carry_and_kind() {
    let server = start_server(None);
    let r = post_form(server.addr(), "/api/graph", &[("source", CONCURRENT)]);
    assert_eq!(r.status, 200);
    // `cols` 只有节点有（groups 也带 name，所以不能用 name 计数）。
    assert_eq!(count_occurrences(&r.body, "\"cols\": "), 2, "nodes 数必须等于 Cell 数：{}", r.body);
    assert!(r.body.contains("\"kind\": \"and\""), "edges 必须含 and：{}", r.body);
    assert!(r.body.contains("\"kind\": \"sync\""), "edges 必须含 sync：{}", r.body);
    // §16.4 要求图上能标注的三样东西：group / 并发上限的字段位 / 键名。
    assert!(r.body.contains("\"group\": \"g1\""), "{}", r.body);
    assert!(r.body.contains("\"slots\": 2"), "groups 要带多包槽位数：{}", r.body);
    assert!(r.body.contains("g1.W1"), "receive 里要能看到包限定键：{}", r.body);
    assert!(r.body.contains("\"is_entry\": true"), "{}", r.body);
    assert!(r.body.contains("\"needs_async\": false"), "没有 .await 的 Cell 不该被标 async：{}", r.body);
    assert!(r.body.contains("\"terminal\": \"exit go with\""), "terminal 要能对上 §16.4：{}", r.body);
    server.stop();
}

fn count_occurrences(hay: &str, needle: &str) -> usize {
    hay.match_indices(needle).count()
}

/// `docs/05` P1-38 ①（2026-10-19 批次裁定）：`terminal` 那一列改读 E010 那同一张表。
///
/// 这一列的**唯一用户面**就是这个端点 —— 2026-10-19 实测：`rscel graph` 打的是 §16.4 的
/// 文本报告（`入口: …` + `⇩/⇧` 两列），里面从来没有 `terminal`，所以 P1-38 条目里那条
/// `rscel graph | grep -c fallthrough` 的复现姿势本来就不成立（改前改后都是 0 命中）。
/// 编辑器把这一列印成「终结方式」那一行：改前 `{ exit go with(y -> v); }` 收尾的 Cell
/// 印的是「（末尾非出口，fallthrough）」，而**同一份响应**的 `outputs` 已经列出了 `v`。
#[test]
fn graph_endpoint_labels_the_exit_held_by_a_headless_block() {
    let blk = r#"entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
{ exit go with(y -> v); }
"#;
    let server = start_server(None);
    let r = post_form(server.addr(), "/api/graph", &[("source", blk)]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        r.body.contains("\"terminal\": \"exit go with（块内）\""),
        "块里那条出口要写成出口、并标出处（与 E010 同判）：{}",
        r.body
    );
    assert!(
        !r.body.contains("fallthrough"),
        "同一份响应里两处不许互相矛盾：{}",
        r.body
    );
    assert!(
        r.body.contains("\"key\": \"v\""),
        "上一段刚拉齐的键集那一列本来就列出 `v`（这一句钉的是「两处同判」不是排版）：{}",
        r.body
    );

    // 反面闸门：`out` 收尾那一格照旧标 fallthrough，`jump` 那一格照旧标 kind。
    let open = blk.replace("{ exit go with(y -> v); }", "out(y);");
    let r2 = post_form(server.addr(), "/api/graph", &[("source", open.as_str())]);
    assert_eq!(r2.status, 200, "{}", r2.body);
    assert!(
        r2.body.contains("\"terminal\": \"（末尾非出口，fallthrough）\""),
        "out 收尾那一格不许被顺带动到：{}",
        r2.body
    );
    assert!(
        r2.body.contains("\"terminal\": \"plain\""),
        "main 那条无条件 plain jump 的读数也不许变（本批只动块形状）：{}",
        r2.body
    );
    server.stop();
}

/// `docs/05` **P1-40** ①（2026-10-19 批次裁定）：末尾那条**不终止本实例**的 jump 不再被
/// 印成它自己的 kind。这一列回答的是「怎么终结」，kind 由**出边**带着（`"kind": "and"`），
/// 改前同一份响应的 `edges` 已经写明那是 and 边、`terminal` 却印 `and`，于是编辑器
/// 「终结方式」那一行读起来像出口，而 `check` 对同一棵树报「分支可达但未收敛」。
///
/// 反面闸门：把 `jump and` 之后补上 `jump sync` + `exit`（合法形状）⇒ 那一列回到
/// `exit go with`，两条读数在两臂逐字相同。
#[test]
fn graph_endpoint_labels_a_non_terminating_jump_tail_as_fallthrough() {
    let open = r#"entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
jump and main go with(y -> v) group g;
"#;
    let closed = open.replace(
        "jump and main go with(y -> v) group g;",
        "jump and main go with(y -> v) group g;\njump sync g;\nexit go with();",
    );
    let server = start_server(None);

    let r = post_form(server.addr(), "/api/graph", &[("source", open)]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        r.body.contains("\"terminal\": \"（末尾非出口，fallthrough）\""),
        "`jump and` 收尾不是出口，那一列要写 fallthrough：{}",
        r.body
    );
    assert!(
        !r.body.contains("\"terminal\": \"and\""),
        "同一份响应里不许再有 kind 形的 terminal：{}",
        r.body
    );
    assert!(
        r.body.contains("\"kind\": \"and\""),
        "摘掉列里的 kind 不许把边上的 kind 一起摘掉（信息还得看得见）：{}",
        r.body
    );

    let r2 = post_form(server.addr(), "/api/graph", &[("source", closed.as_str())]);
    assert_eq!(r2.status, 200, "{}", r2.body);
    assert!(
        r2.body.contains("\"terminal\": \"exit go with\""),
        "补了真出口的那一格照旧是出口，两臂逐字相同（反面闸门）：{}",
        r2.body
    );
    assert!(
        !r2.body.contains("fallthrough"),
        "合法程序里不许出现 fallthrough：{}",
        r2.body
    );
    server.stop();
}

// ---------------------------------------------------------------- /api/trace

#[test]
fn trace_endpoint_yields_steps_with_packet_and_maxitems_is_honoured() {
    let server = start_server(None);
    let r = post_form(server.addr(), "/api/trace", &[("source", CONCURRENT), ("maxItems", "4")]);
    assert_eq!(r.status, 200);
    assert!(r.body.contains("\"steps\": ["), "{}", r.body);
    assert!(count_occurrences(&r.body, "\"seq\": ") >= 4, "至少 and/子实例/sync/exit 几步：{}", r.body);
    assert!(r.body.contains("\"kind\": \"and\""), "{}", r.body);
    assert!(r.body.contains("\"kind\": \"sync\""), "{}", r.body);
    assert!(r.body.contains("x * 2"), "packet 要带子实例的输出值文本：{}", r.body);
    assert!(r.body.contains("\"died\": false"), "{}", r.body);
    assert!(r.body.contains("g1.W1.d"), "sync 的 packet 要用完整多包键：{}", r.body);

    // maxItems=1 → over 的两个实例只模拟 1 个，并且 notes 里写明截断（不静默）。
    let t = post_form(server.addr(), "/api/trace", &[("source", CONCURRENT), ("maxItems", "1")]);
    assert!(t.body.contains("已截断，实际 2 个实例"), "截断必须写进 notes：{}", t.body);
    // 非法 maxItems → 400（而不是默默用默认值）。
    let bad = post_form(server.addr(), "/api/trace", &[("source", CONCURRENT), ("maxItems", "abc")]);
    assert_eq!(bad.status, 400, "{}", bad.body);
    server.stop();
}

// ---------------------------------------------------------------- /api/trace 的入口实参通道（P2-⑲）
//
// 页面与终端共用 `rscel_check::trace` 那一**份**模拟判定，差的只是实参怎么进来：
// 终端是一串 argv（`--arg n=5 --arg 3`），页面是一个表单字段（`args=n=5 3`）。
// 「同形」因此必须拿两边的真读数对，而不是两边各写一遍期望值 —— 下面两个投影把
// 两个表面各自折成同一个 `Sim`，逐步比 `cell/line/kind/text/packet/group/note` 加末尾说明。

/// 与 `cli_smoke::TRACE_ARG_SRC` 同一份形状：入口 `receive(n: i64)`，两条阈值不同的
/// `when`（`n > 1` / `n > 100`）⇒ 判真、判假、以及单槽上「装不下的裸值要点名」三种形状
/// 都能在同一次模拟里读到。
const TRACE_ARG_SRC: &str = r#"entry main;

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

/// 一条步骤在两个表面上的共同形状（字段固定，渲染顺序不同也不影响比较）。
#[derive(Debug, Default, PartialEq, Eq)]
struct Traced {
    cell: String,
    line: String,
    kind: String,
    text: String,
    packet: Vec<String>,
    group: Option<String>,
    note: Option<String>,
}

/// 一次干跑的共同投影：步骤序列 + 末尾说明。
#[derive(Debug, Default, PartialEq, Eq)]
struct Sim {
    steps: Vec<Traced>,
    notes: Vec<String>,
}

/// 取美化 JSON 一行里 `"key": <value>` 的 value 原文（含尾随逗号时去掉它）。
fn json_value_of(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(&format!("\"{key}\": "))?;
    Some(rest.trim_end_matches(',').to_string())
}

/// 解一个 JSON 字符串字面量；解不开就原样留着（宁可读数难看，不要在测试里丢信息）。
fn json_str(raw: &str) -> String {
    rscel_cli::json::unescape_string(raw).unwrap_or_else(|_| raw.to_string())
}

/// `/api/trace` 的响应体 → [`Sim`]。只认 `trace_of_json` 那种「一个字段一行」的输出：
/// `"seq":` 开一条新步骤，`"died": true` 补在它刚写的那一个 packet 项末尾（渲染侧
/// 是 `key=value (died)`）。
fn page_sim(body: &str) -> Sim {
    let mut sim = Sim::default();
    let mut cur: Option<Traced> = None;
    let mut pending_key = String::new();
    let mut in_notes = false;
    for raw in body.lines() {
        let l = raw.trim();
        if in_notes {
            if l == "]" {
                in_notes = false;
            } else if l != "[" {
                sim.notes.push(json_str(l.trim_end_matches(',')));
            }
            continue;
        }
        if let Some(rest) = l.strip_prefix("\"notes\": [") {
            // 空数组渲染成一行 `"notes": []`，非空才是 `[\n … \n]`。
            if rest != "]" {
                in_notes = true;
            }
            continue;
        }
        if json_value_of(l, "seq").is_some() {
            if let Some(step) = cur.take() {
                sim.steps.push(step);
            }
            cur = Some(Traced::default());
            continue;
        }
        let Some(step) = cur.as_mut() else { continue };
        if let Some(v) = json_value_of(l, "cell") {
            step.cell = json_str(&v);
        } else if let Some(v) = json_value_of(l, "line") {
            step.line = v;
        } else if let Some(v) = json_value_of(l, "kind") {
            step.kind = json_str(&v);
        } else if let Some(v) = json_value_of(l, "text") {
            step.text = json_str(&v);
        } else if let Some(v) = json_value_of(l, "key") {
            pending_key = json_str(&v);
        } else if let Some(v) = json_value_of(l, "value") {
            step.packet.push(format!("{pending_key}={}", json_str(&v)));
        } else if l == "\"died\": true" {
            if let Some(last) = step.packet.last_mut() {
                last.push_str(" (died)");
            }
        } else if let Some(v) = json_value_of(l, "group") {
            step.group = if v == "null" { None } else { Some(json_str(&v)) };
        } else if let Some(v) = json_value_of(l, "note") {
            step.note = if v == "null" { None } else { Some(json_str(&v)) };
        }
    }
    if let Some(step) = cur.take() {
        sim.steps.push(step);
    }
    sim
}

/// 一条 `rscel trace` 的步表头（`   1.  main @6  [jump]  jump a when …`）去掉序号前缀。
/// 前导必须是**纯数字 + `.  `**，否则顶部那两行说明会被误认成步骤。
fn step_header(l: &str) -> Option<&str> {
    let dot = l.find(".  ")?;
    let digits = &l[..dot];
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(&l[dot + 3..])
}

/// `rscel trace` 的 stdout → [`Sim`]，与 [`page_sim`] 同一个形状。
/// 渲染格式由 `crates/rscel-cli/src/trace_cli.rs` 的 `render` 定义：步表头一行，
/// `group:` / `packet:` / `note:` 各缩进一行，末尾 `说明:` + `  - …`。
fn cli_sim(stdout: &str) -> Sim {
    let mut sim = Sim::default();
    let mut in_notes = false;
    for raw in stdout.lines() {
        let l = raw.trim();
        if in_notes {
            if let Some(n) = l.strip_prefix("- ") {
                sim.notes.push(n.to_string());
            }
            continue;
        }
        if l == "说明:" {
            in_notes = true;
            continue;
        }
        if let Some(rest) = step_header(l) {
            let mut parts = rest.splitn(3, "  ");
            let head = parts.next().unwrap_or_default();
            let kind = parts.next().unwrap_or_default();
            let text = parts.next().unwrap_or_default();
            let (cell, line) = head.split_once(" @").unwrap_or((head, ""));
            sim.steps.push(Traced {
                cell: cell.to_string(),
                line: line.to_string(),
                kind: kind.trim_start_matches('[').trim_end_matches(']').to_string(),
                text: text.to_string(),
                ..Traced::default()
            });
        } else if let Some(p) = l.strip_prefix("packet: ") {
            if let Some(step) = sim.steps.last_mut() {
                step.packet = p.split("  ").map(|s| s.to_string()).collect();
            }
        } else if let Some(g) = l.strip_prefix("group: ") {
            if let Some(step) = sim.steps.last_mut() {
                step.group = Some(g.to_string());
            }
        } else if let Some(n) = l.strip_prefix("note: ") {
            if let Some(step) = sim.steps.last_mut() {
                step.note = Some(n.to_string());
            }
        }
    }
    sim
}

/// 真起进程跑 `rscel trace`：`run` 那条路把干跑结果写到**真实 stdout**，本测试拿不到，
/// 所以必须 spawn（`CARGO_BIN_EXE_rscel` 保证二进制出自当前树，与页面同一份代码）。
fn trace_process(file: &Path, extra: &[&str]) -> (i32, String) {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_rscel"))
        .arg("trace")
        .arg(file)
        .args(extra)
        .output()
        .expect("跑 rscel trace");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// P2-⑲ 的验收：同一份源码、等价的两边实参，页面 `/api/trace` 与终端 `rscel trace --arg`
/// 模拟出**同一条链路**（逐步字段 + 末尾说明全对齐）。
#[test]
fn trace_endpoint_with_entry_args_simulates_the_same_run_as_the_terminal() {
    let server = start_server(None);
    let dir = temp_dir_tagged("p219-trace");
    let file = dir.join("arg1slot.rscel");
    std::fs::write(&file, TRACE_ARG_SRC).expect("夹具要落得下去");

    // 三格：具名值、具名+位置混写（单槽装不下 ⇒ 必须点名）、以及两边都不给实参。
    let cases: [(&str, &[&str]); 3] = [
        ("n=5", &["--arg", "n=5"]),
        ("n=5 3", &["--arg", "n=5", "--arg", "3"]),
        ("", &[]),
    ];
    for (page_args, cli_args) in cases {
        let r = post_form(server.addr(), "/api/trace", &[("source", TRACE_ARG_SRC), ("maxItems", "4"), ("args", page_args)]);
        assert_eq!(r.status, 200, "args={page_args:?} 页面读数:\n{}", r.body);
        let (code, stdout) = trace_process(&file, cli_args);
        assert_eq!(code, 0, "args={cli_args:?} 终端该退 0（样例 check 零诊断），实际 stdout:\n{stdout}");

        let page = page_sim(&r.body);
        let cli = cli_sim(&stdout);
        assert_eq!(page, cli, "同一份源码 + 等价实参，页面与终端必须同形（args={page_args:?}）\n终端 stdout:\n{stdout}");
        if page_args.is_empty() {
            // 不给实参那一格照样要有步骤，且键全未传值 —— 它是上面那条同形的对照，
            // 少了它「两边同为空」也能把 assert_eq 蒙过去。
            assert!(!page.steps.is_empty(), "无实参时仍有入口那几步：{}", r.body);
            assert!(
                page.steps.iter().all(|s| s.packet.iter().all(|p| !p.ends_with("=5"))),
                "没给实参却有 5，说明投影函数读错了：{}",
                r.body
            );
        } else {
            assert!(
                page.steps.iter().any(|s| s.packet.iter().any(|p| p.ends_with("=5"))),
                "给了 args 就必须把 5 传进链路（P2-⑱(c) 的症状正是这里全 (unbound)），页面读数:\n{}\n终端 stdout:\n{stdout}",
                r.body
            );
        }
    }

    // 逗号和空格是同一个分隔口径（`docs/02` §11.3 写进页面的那条边界）。
    let spaced = page_sim(&post_form(server.addr(), "/api/trace", &[("source", TRACE_ARG_SRC), ("args", "n=5,3")]).body);
    let plain = page_sim(&post_form(server.addr(), "/api/trace", &[("source", TRACE_ARG_SRC), ("args", "n=5 3")]).body);
    assert_eq!(spaced, plain, "逗号与空格必须切出同一串实参");

    server.stop();
    remove_under_temp(&dir);
}

// ---------------------------------------------------------------- /api/build

/// P2-③a：连点两次 build 必须**命中增量缓存**，而改了源码那一次必须**不命中**。
///
/// 为什么这条测试值得存在：`docs/05` P2 ③ 落地时就实测过「编辑器那条路径永远吃不到缓存」
/// （`build_cache.rs` 模块头写着这件事，键含产物名而产物名每次递增），而当时**没有任何运行时
/// 读数会红** —— 只有静态审查能看出来。现在产物名固定成 `<prefix>-last`，
/// 这一格的行为全靠这条测试钉住，两个方向都要钉：
/// ① 同一条源文本第二次必须命中（这是收益本身）；
/// ② **改了源文本绝不许命中**（这是稳定名的全部风险：一旦键少了生成的 `.rs` 字节，
///    用户点一下 build 拿到的是上一个程序的产物 —— 那比慢得多严重）。
#[test]
fn consecutive_builds_hit_the_cache_but_a_changed_source_does_not() {
    let server = start_server(None);
    let src = "cell main;\nreceive();\njump a go with(6 -> x);\n\ncell a;\nreceive(x);\nout(\"edited=\", x);\nexit go with();\n";

    let first = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    let exe1 = extract_string(&first.body, "exePath").expect("exePath");
    let err1 = extract_string(&first.body, "stderr").unwrap_or_default();
    assert_eq!(extract_number(&first.body, "exit"), Some(0), "冷构建该成功，stderr:\n{err1}");
    assert!(exe1.ends_with("-last.exe"), "产物名必须是稳定名（否则缓存键每次都不同）：{exe1}");
    assert!(!err1.contains("增量缓存命中"), "第一次是这条命令行的首次构建，不许报命中：{err1}");
    let out1 = extract_string(&first.body, "stdout").unwrap_or_default();
    assert!(out1.contains("edited=") && out1.contains('6'), "stdout 该来自真运行：{out1:?}");

    let second = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    let exe2 = extract_string(&second.body, "exePath").expect("exePath");
    let err2 = extract_string(&second.body, "stderr").unwrap_or_default();
    assert_eq!(extract_number(&second.body, "exit"), Some(0), "命中路径也该成功，stderr:\n{err2}");
    assert_eq!(exe1, exe2, "同一个会话的连点必须落在同一个产物名上");
    assert!(err2.contains("增量缓存命中"), "同一条命令行第二次必须命中，这才是 P2-③a 的收益：{err2}");
    assert_eq!(extract_string(&second.body, "stdout").unwrap_or_default(), out1, "命中产物运行结果要一致");

    // 改一个常数：产物名相同，但身份里的 `generated_rs` 变了 → 必须重编、必须跑出 7。
    let changed = src.replace("(6 -> x)", "(7 -> x)");
    let third = post_form(server.addr(), "/api/build", &[("source", &changed), ("mode", "debug")]);
    let err3 = extract_string(&third.body, "stderr").unwrap_or_default();
    assert_eq!(extract_number(&third.body, "exit"), Some(0), "改文本后的构建该成功，stderr:\n{err3}");
    assert_eq!(extract_string(&third.body, "exePath").expect("exePath"), exe1, "仍然用同一个稳定名");
    assert!(!err3.contains("增量缓存命中"), "改了源码还命中 = 把上一个程序的产物端给用户：{err3}");
    let out3 = extract_string(&third.body, "stdout").unwrap_or_default();
    assert!(out3.contains('7') && !out3.contains('6'), "产物必须真反映新文本：{out3:?}");
    server.stop();
}

/// P2-③a 的退路：稳定名那个位置**写不进去**时，退回递增名并把原因说出来。
///
/// 递增名原本绕开的就是「运行中的 exe 不能被替换」，所以固定名字之后必须有退路，
/// 否则上一次产物还在跑的这一类点击会直接变成 rustc 的 IO 失败。
/// 这里用**同名目录**模拟"写不进去"（以写方式打开目录必然失败），
/// 比真起一个进程占住 exe 稳定（那种写法会随调度先后随机红）。
#[test]
fn an_unwritable_stable_artifact_falls_back_to_an_incrementing_name_with_a_reason() {
    let server = start_server(None);
    let session = server.session();
    let blocker = session.artifact_dir.join(format!("{}-last.exe", session.build_prefix));
    std::fs::create_dir_all(&blocker).expect("占位目录必须能建");

    let src = "cell main;\nreceive();\njump a go with(6 -> x);\n\ncell a;\nreceive(x);\nout(\"edited=\", x);\nexit go with();\n";
    let r = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    let exe = extract_string(&r.body, "exePath").expect("exePath");
    let err = extract_string(&r.body, "stderr").unwrap_or_default();

    assert_eq!(extract_number(&r.body, "exit"), Some(0), "退路必须仍然构建成功，stderr:\n{err}");
    assert!(!exe.ends_with("-last.exe"), "那个位置写不进去却仍报稳定名 = 说了假话：{exe}");
    assert!(exe.contains(&session.build_prefix), "退回的名要还是本会话的：{exe}");
    assert!(err.contains("写不进去"), "必须说清楚为什么退：{err}");
    assert!(err.contains("重编 rustc"), "还必须说清代价（这一格必然 miss）：{err}");

    // 占位目录清掉，同一会话的下一次要能回到稳定名（这正是退路注释里承诺的行为）。
    std::fs::remove_dir(&blocker).expect("占位目录要能清掉");
    let back = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    let exe_back = extract_string(&back.body, "exePath").expect("exePath");
    let err_back = extract_string(&back.body, "stderr").unwrap_or_default();
    assert_eq!(extract_number(&back.body, "exit"), Some(0), "恢复后的构建该成功，stderr:\n{err_back}");
    assert!(exe_back.ends_with("-last.exe"), "占位清掉后必须回到稳定名：{exe_back}");
    server.stop();
}

/// P2-⑦：上一次 run 之后稳定名产物**还被一个共享句柄读着**时，build 不许撞 linker，要走退路。
///
/// 这条测试是 `docs/05` ③d 追了约 60 次才抓到名字的那一条红的确定性版本：
/// 改前 `api::exe_replacement_blocked` 用「以写方式打开」判可覆盖，而 std 默认交出的共享位是
/// `READ|WRITE|DELETE` —— 拿着句柄的那一侧放行写访问，所以探针说"能覆盖"；
/// 紧接着 `link.exe` 用 `dwShareMode = 0` 打开同一个位置（它自己不给任何共享位），
/// 按 Windows 的双向共享检查必然失败 ⇒ `error: linking with \`link.exe\` failed: exit code: 1104`
/// ⇒ 构建退 2。用户形态就是"点 run 之后立刻点 build，偶发一次编译失败"。
///
/// 改后判据按 linker 那个方向问（写访问 + 不给共享位），这一格判"写不进去"，
/// 于是走 P2-③a 已有的退路：换递增名 + 说明原因 + **构建照样成功**。
///
/// 只在 Windows 上有这一语义（POSIX 无共享掩码），整条 `cfg(windows)`。
/// 形状是确定性的：句柄就在同一个进程的另一处拿着，不赌调度、不需要外部工具。
#[test]
#[cfg(windows)]
fn a_stable_artifact_still_held_by_a_handle_falls_back_instead_of_failing_the_link() {
    let server = start_server(None);
    let src = "cell main;\nreceive();\njump a go with(6 -> x);\n\ncell a;\nreceive(x);\nout(\"edited=\", x);\nexit go with();\n";

    // 第一次构建拿到稳定名产物（后面要拿它的句柄）。
    let first = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    let exe1 = extract_string(&first.body, "exePath").expect("exePath");
    let err1 = extract_string(&first.body, "stderr").unwrap_or_default();
    assert_eq!(extract_number(&first.body, "exit"), Some(0), "冷构建该成功，stderr:\n{err1}");
    assert!(exe1.ends_with("-last.exe"), "第一次该落在稳定名上：{exe1}");

    // 以 std 默认共享位（READ|WRITE|DELETE）打开自己：写访问被放行，但持有者要读。
    let held = std::fs::File::open(&exe1).expect("刚建出来的产物必须能以读方式打开");

    // 改了常数 ⇒ 身份变了 ⇒ 必须真过 linker，这一格才会暴露探针的问题。
    let changed = src.replace("(6 -> x)", "(7 -> x)");
    let second = post_form(server.addr(), "/api/build", &[("source", &changed), ("mode", "debug")]);
    let exe2 = extract_string(&second.body, "exePath").expect("exePath");
    let err2 = extract_string(&second.body, "stderr").unwrap_or_default();
    let exit2 = extract_number(&second.body, "exit");
    // 改前这里拿到的是 2 + `linking with \`link.exe\` failed: exit code: 1104`。
    assert_eq!(exit2, Some(0), "产物被共享句柄占住时该走退路而不是失败，stderr:\n{err2}");
    assert!(!exe2.ends_with("-last.exe"), "那个位置 linker 写不进去却仍报稳定名 = 说了假话：{exe2}");
    assert!(err2.contains("写不进去"), "必须说清楚为什么退：{err2}");
    assert!(err2.contains("重编 rustc"), "还必须说清代价（这一格必然 miss）：{err2}");
    let out2 = extract_string(&second.body, "stdout").unwrap_or_default();
    assert!(out2.contains('7') && !out2.contains('6'), "退路产物必须真反映新文本：{out2:?}");

    // 放开句柄 ⇒ 下一次回到稳定名（否则"稳定名 + 缓存"的收益就永久没了）。
    drop(held);
    let third = post_form(server.addr(), "/api/build", &[("source", &changed), ("mode", "debug")]);
    let exe3 = extract_string(&third.body, "exePath").expect("exePath");
    let err3 = extract_string(&third.body, "stderr").unwrap_or_default();
    assert_eq!(extract_number(&third.body, "exit"), Some(0), "释放后的构建该成功，stderr:\n{err3}");
    assert!(exe3.ends_with("-last.exe"), "句柄释放后必须回到稳定名：{exe3}");
    server.stop();
}

/// `/api/build`：真跑 rustc、真运行产物、真取回映射后的诊断。
///
/// 这是最慢的一条（要编译），但任务书要求「四个端点各自是否真被测试打到」，
/// 而且 `stdout` 字段的语义（= 产物运行输出）只能靠真跑验证。
#[test]
fn build_endpoint_compiles_runs_and_exposes_artifacts() {
    let server = start_server(None);
    let src = "cell main;\nreceive();\njump a go with(6 -> x);\n\ncell a;\nreceive(x);\nout(\"edited=\", x);\nexit go with();\n";
    let r = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    assert_eq!(r.status, 200, "build 端点不该因编译失败而 500：{}", r.body);
    for key in ["\"exit\"", "\"rsPath\"", "\"mapPath\"", "\"exePath\"", "\"stdout\"", "\"stderr\"", "\"mapped\""] {
        assert!(r.body.contains(key), "缺字段 {key}：{}", r.body);
    }
    let exit = extract_number(&r.body, "exit").expect("必须有 exit 字段");
    assert_eq!(exit, 0, "build 应当成功，stderr:\n{}", extract_string(&r.body, "stderr").unwrap_or_default());
    // 生成物的 `out!` 是按空格串参的（`out("edited=", x)` → `edited= 6 `），
    // 所以这里只断言两个片段都在，不去猜它的分隔符。
    let printed = extract_string(&r.body, "stdout").unwrap_or_default();
    assert!(printed.contains("edited=") && printed.contains('6'), "stdout 要真来自运行产物，实际 {printed:?}：{}", r.body);

    // 上一次产物能被 GET /api/source 读回来（前端的「生成物」页签就靠它）。
    let rs = get(server.addr(), "/api/source?kind=rs");
    assert_eq!(rs.status, 200);
    assert!(rs.body.contains("fn") && rs.body.contains("main"), "生成的 .rs 文本：{}…", &rs.body[..rs.body.len().min(200)]);
    let map = get(server.addr(), "/api/source?kind=map");
    assert_eq!(map.status, 200);
    assert!(map.body.contains("\"map\""), "map.json 里应有映射表：{}…", &map.body[..map.body.len().min(200)]);

    // 未知 mode → 400；构建产物目录在 temp 下，不碰用户的源文件目录。
    let bad = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "turbo")]);
    assert_eq!(bad.status, 400, "{}", bad.body);
    server.stop();
}

/// §15.3 × 终极目标 2：`mode=debug` 的构建把**运行期事件流**回传给前端。
///
/// 编辑器做拓扑调试时要的不是「编译过了」而是「运行时到底发生了些什么」：
/// `api.rs` 已经把产物的 stderr 原样带进 `stderr` 字段（`// 产物运行期 stderr` 那一节），
/// 这条测试钉住这条数据通路存在、且 release 模式确实一行都不带（§15.3「release 全部删除」）。
#[test]
fn debug_mode_build_endpoint_streams_trace_events() {
    let server = start_server(None);
    let src = "entry main;\n\ncell main;\nreceive();\nlet items = [1i64, 2i64];\njump and w over items concurrent_limit = 1 group g1;\njump sync g1;\nout(\"synced\");\nexit go with();\n\ncell w;\nreceive(x: i64);\ndie;\n";

    let r = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    assert_eq!(r.status, 200, "build 端点不该 500：{}", r.body);
    let exit = extract_number(&r.body, "exit").expect("必须有 exit 字段");
    let stderr = extract_string(&r.body, "stderr").unwrap_or_default();
    assert_eq!(exit, 0, "build 应当成功，stderr:\n{stderr}");
    assert!(
        stderr.contains("// 产物运行期 stderr"),
        "埋点走的是产物运行期 stderr 这一节：{stderr:?}"
    );
    assert!(
        stderr.contains("[rsc] group g1 derive main -> w limit=1 items=2 @ 6:1 send=[]"),
        "整组派生行要带运行期的真实 limit/items 与 DSL 位置，实际:\n{stderr}"
    );
    assert!(
        stderr.contains("[rsc] group g1 permit cell=w release died=true"),
        "每实例的 died 标记是「谁死了」的唯一真相来源，实际:\n{stderr}"
    );
    let stdout = extract_string(&r.body, "stdout").unwrap_or_default();
    assert!(
        !stdout.contains("[rsc] "),
        "埋点不能污染 stdout（前端的「结果」区仍以程序自己的输出为准）: {stdout:?}"
    );

    // 同一份 DSL 走 release：回传的 stderr 里一行埋点都不许有。
    let rel = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "release")]);
    assert_eq!(rel.status, 200, "{}", rel.body);
    assert_eq!(
        extract_number(&rel.body, "exit").expect("exit"),
        0,
        "release 也应构建成功"
    );
    let rel_err = extract_string(&rel.body, "stderr").unwrap_or_default();
    assert!(
        !rel_err.contains("[rsc] "),
        "release 的产物不该有任何埋点: {rel_err:?}"
    );
    server.stop();
}

/// 从 JSON 里粗取一个字符串字段（只为测试断言，不当 JSON 解析器用）。
fn extract_string(body: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\": \"");
    let at = body.find(&pat)? + pat.len();
    let mut out = String::new();
    let mut escaped = false;
    for c in body[at..].chars() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some(out);
        } else {
            out.push(c);
        }
    }
    None
}

#[test]
fn build_endpoint_reports_mapped_dsl_position_on_rust_error() {
    let server = start_server(None);
    // check 全过、但生成物编译不过的写法：把 String 直接当 i64 传（D2 推不出就报
    // compile_error!，推得出就是类型不匹配）—— 两条路都会留下 RSC-E900/E901。
    let src = "cell main;\nreceive();\njump a go with(\"文本\" -> x);\n\ncell a;\nreceive(x);\nlet y: i64 = x;\nout(y);\nexit go with();\n";
    let r = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    let exit = extract_number(&r.body, "exit").expect("exit");
    if exit == 0 {
        // 生成物真编译过了（D2 把 x 当字符串、`let y: i64 = x` 由 rustc 拦下才成立；
        // 万一将来这条能通过，也必须在这里显式失败，而不是静默跳过断言）。
        panic!("这条样例本该编译失败，请改断言：build exit=0，stderr 已含成功文本");
    }
    assert_eq!(exit, 2, "rustc 失败按 §4.1 退 2：{}", r.body);
    assert!(r.body.contains("RSC-E900") || r.body.contains("RSC-E901"), "mapped 里要有反映射后的码：{}", r.body);
    server.stop();
}

/// docs/05 **P1-14**：产物跑成非 0 时，`/api/build` 的 `exit` 是**这次点 build 的最终结果**，
/// 不再只看编译那一步。
///
/// 为什么这条必须走真 HTTP + 真 rustc + 真产物：改前那一格逐字是「`check` 退 0、`build` 成功、
/// 产物 panic 退 **101**，而响应是 `"exit": 0` + `"stdout": ""`」——单请求也成立的静默成功。
/// 前端那一枚 pill 只读这一个字段（`editor.html`：
/// `pill.textContent = r.exit === 0 ? "构建+运行 OK" : \`退出码 ${r.exit}\``），
/// 于是用户看到的是一片**绿**配一个空输出页签。`api::tests` 那五条钉的是映射本身，
/// 这一条钉的是「映射真的接在了对外响应字段上」—— 少了它，把 `merge_run_exit` 的返回值
/// 扔掉照样全绿。
///
/// 断言按条目要求**不只看 `exit`**：`stdout` 为空、失败说明在 `stderr` 里、产物真的存在
/// （最后这一条是把它和 P2-⑩ 那种「文件根本没了」分开 —— 那一条修的是并发串台，这一条不是）。
#[test]
fn a_product_that_panics_at_runtime_is_not_reported_as_a_successful_build() {
    let server = start_server(None);
    // `black_box` 那层守卫是必要的：裸 `panic!` 会让后面那句 `out` 被判成 `unreachable_code`
    // 告警（实测有），夹具就混进一条与本条无关的 rustc 诊断。
    let src = "cell main;\nreceive();\nextern rust { if std::hint::black_box(true) { panic!(\"boom\"); } }\n\
               out(\"never=\", 1i64);\nexit go with();\n";
    let r = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "debug")]);
    assert_eq!(r.status, 200, "build 端点不该因运行期失败而 500：{}", r.body);

    let stderr = extract_string(&r.body, "stderr").unwrap_or_default();
    let exit = extract_number(&r.body, "exit").expect("必须有 exit 字段");
    assert_eq!(exit, 101, "编译 0 + 产物退 101 ⇒ 这次 build 的最终结果就是 101，stderr:\n{stderr}");

    let stdout = extract_string(&r.body, "stdout").expect("stdout 字段要在");
    assert!(stdout.is_empty(), "panic 前那句 out 也没打成用户可见的输出：{stdout:?}");
    assert!(stderr.contains("产物退出码 Some(101)"), "要能看出失败出在**运行**那一步：{stderr:?}");
    assert!(stderr.contains("boom"), "panic 正文要端给用户：{stderr:?}");

    // 产物确实构建出来过（P1-14 的形状是"编译成功、运行失败"，不是 P2-⑩ 的"文件没了"）。
    let exe = extract_string(&r.body, "exePath").expect("exePath 字段要在");
    assert!(Path::new(&exe).exists(), "编译成功 ⇒ 产物该真在那儿，实际 {exe:?}");

    // 前端一个字没改，靠的就是"这个字段现在等价于构建+运行"这一条 —— 把耦合点钉在页面文本里，
    // 谁将来改判据就必须同时动这条断言。
    let page = get(server.addr(), "/");
    assert_eq!(page.status, 200);
    assert!(
        page.body.contains("r.exit === 0 ? \"构建+运行 OK\""),
        "pill 的成功判据必须还是 `exit === 0` 这一处"
    );
    server.stop();
}

/// `/api/build` 也要把 check 层的告警带到前端（docs/05 P2-④ 的编辑器那一半）。
///
/// **顺带把"要不要并进 `mapped`"这个裁决钉死**：不并。`mapped` 的语义是「rustc 诊断已经
/// 反映射回 DSL 位置」（只切 RSC-E900/E901 两族行），而 check 告警天生就带 DSL 的
/// 行列与 cell 名，不属于那一族；它经 sink 进 `stderr` 字段，前端构建页签逐字显示 `stderr`
/// （`editor.html` 的 `buildAndRun`），诊断面板的数据另有 `/api/check` 供 —— 下面两条断言
/// 就是把这两条通路各自钉一次。
#[test]
fn build_endpoint_surfaces_check_warnings_in_stderr() {
    let server = start_server(None);
    let src = "cell main;\nreceive();\nlet items: Vec<i64> = vec![1i64, 2i64];\nlet cfg = 7i64;\n\
               jump and w go with(cfg -> bogus) over items group g1;\njump sync g1;\nexit go with();\n\n\
               cell w;\nreceive(x: i64);\nexit go with();\n";

    let r = post_form(server.addr(), "/api/build", &[("source", src), ("mode", "release")]);
    assert_eq!(r.status, 200, "build 端点不该因告警而 500：{}", r.body);
    assert_eq!(extract_number(&r.body, "exit"), Some(0), "告警不阻断一键 build+run：{}", r.body);
    let stderr = extract_string(&r.body, "stderr").unwrap_or_default();
    assert!(stderr.contains("不在任何目标的 receive 键里"), "告警正文要进 stderr 字段，实际:\n{stderr}");
    assert!(stderr.contains("check: 2 cells, 0 errors, 1 warnings"), "计数行要与 CLI 同形，实际:\n{stderr}");

    // 同一个前端的 check 端点本来就能看到这条告警（P1-3 落地时就有），这里确认两边
    // 说的是同一件事：一条告警，不是错误。
    let chk = post_form(server.addr(), "/api/check", &[("source", src)]);
    assert!(chk.body.contains("\"errors\": 0"), "{}", chk.body);
    assert!(chk.body.contains("\"warnings\": 1"), "{}", chk.body);
    server.stop();
}

// ---------------------------------------------------------------- /api/save

#[test]
fn save_endpoint_writes_inside_workdir_and_rejects_every_escape() {
    let server = start_server(None);
    let workdir = server.session().workdir.clone();

    // 允许：工作目录直接下面的 .rscel
    let ok = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "saved.rscel")]);
    assert_eq!(ok.status, 200, "{}", ok.body);
    assert!(ok.body.contains("\"ok\": true"), "{}", ok.body);
    let written = workdir.join("saved.rscel");
    assert!(written.exists(), "保存必须真的落盘：{}", written.display());
    assert_eq!(std::fs::read_to_string(&written).unwrap(), LEGAL);

    // 拒绝：`..` 逃逸 / 绝对路径 / 错后缀 / 子目录
    for (case, file) in [
        (".. 逃逸", "../escaped.rscel"),
        ("绝对路径越界", "/tmp/outside.rscel"),
        ("错后缀", "notes.txt"),
        ("子目录", "sub/inner.rscel"),
    ] {
        let r = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", file)]);
        assert_eq!(r.status, 400, "{case} 必须被拒（file={file}）：{}", r.body);
        assert!(r.body.contains("\"error\""), "{case} 的 400 要带理由：{}", r.body);
    }
    assert!(!Path::new("/tmp/outside.rscel").exists(), "被拒的请求绝不能已经写了文件");
    assert!(!workdir.join("escaped.rscel").exists(), "逃逸的相对路径不该在工作目录外面留下文件");

    // 缺 source 字段 → 400 而不是 panic
    let missing = post_form(server.addr(), "/api/save", &[("file", "x.rscel")]);
    assert_eq!(missing.status, 400, "{}", missing.body);

    server.stop();
    remove_under_temp(&workdir);
}

/// P1-9 用的夹具文档（登记时那条复现命令写的就是这一份：带 `entry`、只一个 cell、`die` 收尾）。
const P19_DOC: &str = "entry main;\n\ncell main;\nreceive();\ndie;\n";

/// 建一个带 pid+纳秒的独立临时目录（P1-9 那两格要三个互不相干的目录：文档父目录、
/// 显式写根、以及「绝不能落在那里」的对照点）。
fn temp_dir_tagged(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rscel-edit-test-{}-{}-{}", tag, std::process::id(), nanos()));
    std::fs::create_dir_all(&dir).expect("临时目录必须能建");
    dir
}

/// 同 [`start_server`]，但整份 `EditOptions` 由调用方给。
///
/// 为什么非要多这一个口子：`start_server` 永远注入 `workdir: Some(临时目录)`，
/// 于是「不给 `--workdir` 时写根到底从哪来」这一格在它手里**不存在** —— 而那正是 P1-9 的 (a)。
/// 复用注入好的 helper 会测出一片假绿。
fn start_server_with(opts: EditOptions) -> Server {
    let server = Server::start(&opts).expect("127.0.0.1:0 绑定必须成功");
    assert_eq!(server.addr().ip().to_string(), "127.0.0.1", "只能绑回环，不能绑 0.0.0.0");
    server
}

/// 删临时目录，但**先确认它真的在 `temp_dir()` 下面**。
///
/// 这一道不是防御性冗余，是本批实测踩出来的：上面三条既有用例把清理目标写成
/// `server.session().workdir`（而不是自己注入的那个值）。2026-10-15 做 P1-9 撤除打靶时
/// 把 `Session::new` 的显式写根接错 ⇒ `session().workdir` 变成**进程 cwd**
/// （= `crates/rscel-cli`），于是那行 `remove_dir_all` 把整棵包目录删掉了
/// （18 个文件当场没了，靠 index `git checkout` 才恢复）。
/// 加这道闸 ⇒ 同一个错只会让那条用例红，不会连带删库。
fn remove_under_temp(dir: &Path) {
    assert!(
        dir.starts_with(std::env::temp_dir()),
        "清理目标必须在 temp_dir 下面，收到 {}（这一格红，但别让它删到仓库里）",
        dir.display()
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// P1-9 裁定 (a)：带文件启动、不给 `--workdir` ⇒ 写根 = **文档的父目录**，
/// 「另存一个新 `.rscel`」落在文档旁边。
/// 改前的实测形状是它落在**进程 cwd**（登记时 `edit target/scratch/doc/named.rscel`
/// 写出了「仓库根 \ brand_new.rscel」），所以下面那条 cwd 断言不是装饰，
/// 而是那条缺陷的复现点 —— 把 (a) 撤掉就红在那里。
#[test]
fn a_session_started_with_a_document_saves_next_to_that_document() {
    let doc_dir = temp_dir_tagged("p19-a-doc");
    let doc = doc_dir.join("named.rscel");
    std::fs::write(&doc, P19_DOC).expect("夹具文档要落得下去");
    // 预先建好子目录：让「子目录被拒」红在**「只许直接下面」**那一条判据上，
    // 而不是红在「目录不存在」（两条都是 400，只有建过的才证明前者还在）。
    std::fs::create_dir_all(doc_dir.join("inside")).unwrap();

    let server = start_server_with(EditOptions { file: Some(doc.clone()), port: 0, workdir: None });
    assert_eq!(server.session().workdir, doc_dir, "不给 --workdir 时写根就是文档的父目录");

    let r = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "brand_new.rscel")]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(doc_dir.join("brand_new.rscel").exists(), "新建文件必须落在文档旁边");
    let cwd = std::env::current_dir().expect("读得到进程 cwd");
    assert!(!cwd.join("brand_new.rscel").exists(), "绝不能落进进程 cwd（{}）—— 那正是 P1-9 登记的那件事", cwd.display());

    // 拒绝面一个字没变（裁定点名要补的第二格：越界仍拒）
    for (case, file) in [
        ("`..` 逃逸", "../evil.rscel"),
        ("写根的子目录", "inside/inner.rscel"),
        ("错后缀", "notes.txt"),
    ] {
        let bad = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", file)]);
        assert_eq!(bad.status, 400, "{case} 必须仍被拒（file={file}）：{}", bad.body);
    }
    assert!(!doc_dir.join("evil.rscel").exists(), "被拒的请求绝不能已经写了文件");
    assert!(!doc_dir.join("inside").join("inner.rscel").exists(), "被拒的请求绝不能已经写了文件");

    // 白名单的另一头不受影响：空文件名仍 = 存回启动时那个文档。
    let back = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "")]);
    assert_eq!(back.status, 200, "空文件名要存回文档本身：{}", back.body);
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), LEGAL, "「存回文档」这一条没被写根改动带跑");

    server.stop();
    remove_under_temp(&doc_dir);
}

/// P1-9 裁定 (b)：显式 `--workdir` **覆盖**默认写根（不带文件时就直接用它，不再碰 cwd）。
/// 同时钉住白名单的另一头：换了写根不能把「启动时那个文件本身」挤掉。
#[test]
fn an_explicit_workdir_overrides_the_document_parent() {
    let doc_dir = temp_dir_tagged("p19-b-doc");
    let wdir = temp_dir_tagged("p19-b-workdir");
    let doc = doc_dir.join("named.rscel");
    std::fs::write(&doc, P19_DOC).unwrap();

    let server = start_server_with(EditOptions { file: Some(doc.clone()), port: 0, workdir: Some(wdir.clone()) });
    assert_eq!(server.session().workdir, wdir, "--workdir 就是最终写根");

    let r = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "brand_new.rscel")]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(wdir.join("brand_new.rscel").exists(), "新建文件落在 --workdir 直接下面");
    assert!(!doc_dir.join("brand_new.rscel").exists(), "显式值覆盖了默认的文档父目录，同一次保存只该落一处");

    // 文档本身仍可写（绝对路径 = 启动时那个文件），这一头不受写根搬迁影响。
    let abs = doc.to_string_lossy().to_string();
    let back = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", abs.as_str())]);
    assert_eq!(back.status, 200, "写根之外仍允许启动时指定的那个文件本身：{}", back.body);

    // 而写根旁边的东西照样拒：`../doc/…` 想绕回文档目录，靠 `..` 那一条先拦。
    let sib = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "../doc/named.rscel")]);
    assert_eq!(sib.status, 400, "`..` 逃逸照样拒：{}", sib.body);

    server.stop();
    remove_under_temp(&doc_dir);
    remove_under_temp(&wdir);
}

// ---------------------------------------------------------------- 路径文案（P1-17）

/// `docs/05` P1-17 的**端到端**那一格（这一族现场本来就是 HTTP 响应，单测只到 `save_target`
/// 返回的那串字）：400 的理由正文与 200 的回执里，路径都得是用户抄得下来的形状。
///
/// 为什么断的是解过 JSON 转义的那一份而不是原始 body：原始 body 里 `\\?\` 是写成
/// `\\\\?\\` 的，直接对原始 body 判"不含 `\\?\`"会**恒真** —— 那正是一条假闸门
/// （本批第一版就这么绿过一次，被撤除打靶当场抓出）。
#[test]
fn the_save_endpoints_answer_with_paths_a_user_can_copy() {
    let doc_dir = temp_dir_tagged("p117-copy-text");
    let doc = doc_dir.join("named.rscel");
    std::fs::write(&doc, P19_DOC).expect("夹具文档要落得下去");
    std::fs::create_dir_all(doc_dir.join("inside")).unwrap();
    // 写根刻意注入 `/` 形状（用户在命令行就是这么敲、横幅印的也是这一份）：不这么造的话
    // 这一格的 temp 路径本来就全是反斜杠，「混分隔符」那半步在端到端侧**没人判得到** ——
    // A2 那一刀在这里零杀伤就是这么来的（2026-10-18 实测，补于同一批）。
    let slashed_wdir = PathBuf::from(doc_dir.to_string_lossy().replace('\\', "/"));
    let server = start_server_with(EditOptions { file: Some(doc.clone()), port: 0, workdir: Some(slashed_wdir) });

    // 拒绝那一格：仍然 400、仍然点名那两个位置，只是不再带 verbatim 前缀
    let bad = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "inside/inner.rscel")]);
    assert_eq!(bad.status, 400, "白名单一个字没放宽：{}", bad.body);
    let err = extract_string(&bad.body, "error").expect("error 字段要在");
    assert!(err.contains("只允许写工作目录") && err.contains("：拒绝"), "拒绝口径一字未改：{err}");
    assert!(!err.contains(r"\\?\"), "400 正文里不许出现 verbatim 前缀：{err}");
    assert!(!err.contains(r"\\.\") , "设备名前缀同样不该漏进正文：{err}");
    if cfg!(windows) {
        assert!(!err.contains('/'), "Windows 上这条正文只该有一套分隔符：{err}");
    }
    assert!(err.contains(&doc_dir.to_string_lossy().replace('/', "\\")), "印的必须是判据比过的那个根：{err}");

    // 成功那一格：回执与 `file` 字段同一串、无 `\\?\`、无混分隔符，而且**那串字指得着真文件**
    let ok = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "brand_new.rscel")]);
    assert_eq!(ok.status, 200, "{}", ok.body);
    let file = extract_string(&ok.body, "file").expect("file 字段要在");
    let message = extract_string(&ok.body, "message").expect("message 字段要在");
    assert_eq!(message, format!("已保存到 {file}"), "回执两处必须印同一个位置");
    // 期望串用 `doc_dir.join(...)` 自己算（不过 `path_text`）：Windows 上那必然是反斜杠形状，
    // 撤掉"统一分隔符"那半步时这里就红；POSIX 上 join 本来就用 `/`，同一句判据两边都成立。
    assert_eq!(file, doc_dir.join("brand_new.rscel").to_string_lossy(), "回执必须指到写根直接下面那个文件");
    assert!(!file.contains(r"\\?\"), "回执里不许出现 verbatim 前缀：{file}");
    assert!(!(file.contains('/') && file.contains('\\')), "回执里不许混着印两种分隔符：{file}");
    assert_eq!(std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file} 必须是读得回来的真路径：{e}")), LEGAL);
    assert!(!doc_dir.join("inside").join("inner.rscel").exists(), "被拒那一条没落盘");

    server.stop();
    remove_under_temp(&doc_dir);
}

// ---------------------------------------------------------------- 回执闭环（P1-34）

/// `docs/05` P1-34 的第 ① 格（绝对路径启动）：另存成一个新文件之后，页面上**再按保存**要还能落下去。
/// 改前实测 400，理由逐字 `绝对路径只允许启动时指定的文件：…\named.rscel` —— 因为回执交回的是
/// 目标的全路径，而绝对路径那一支只认启动文件；前端只会把回执原样回传
/// （`editor.html`：`state.file = r.file`，下一次 POST `state.file`）。
///
/// 为什么必须走真 HTTP：这一格判的是「回执的形状」与「入口的形状」对不对得上，
/// 中间那次 JSON 转义 + 表单回传 + `save_target` 的分支选择只有在一条真请求里才成链。
#[test]
fn saving_twice_to_the_same_new_file_keeps_working() {
    let doc_dir = temp_dir_tagged("p134-roundtrip");
    let doc = doc_dir.join("named.rscel");
    std::fs::write(&doc, P19_DOC).expect("夹具文档要落得下去");
    let other = doc_dir.join("other.rscel");
    std::fs::write(&other, "SENTINEL").expect("对照夹具要落得下去");

    let server = start_server_with(EditOptions { file: Some(doc.clone()), port: 0, workdir: None });
    let first = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "brand_new.rscel")]);
    assert_eq!(first.status, 200, "{}", first.body);
    let receipt = extract_string(&first.body, "file").expect("file 字段要在");
    assert!(Path::new(&receipt).is_absolute(), "回执必须是页面能原样回传的全路径，实测：{receipt}");

    // 第二次、第三次按保存：POST 上去的就是上一次的回执（页面只有这一个路径来源）
    for i in 2..=3 {
        let again = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", receipt.as_str())]);
        assert_eq!(again.status, 200, "第 {i} 次保存必须 200：{}", again.body);
        assert_eq!(
            extract_string(&again.body, "file").as_deref(),
            Some(receipt.as_str()),
            "每一次回执都要指同一个文件"
        );
    }
    assert_eq!(std::fs::read_to_string(doc_dir.join("brand_new.rscel")).unwrap(), LEGAL, "写的一直是那一份");

    // **反向闸门**（条目明写"否则就是把白名单做没了"）：放行只到"本会话刚落成的那一个"为止，
    // 同一个写根里另一个 `.rscel` 的绝对路径照样 400，而且一个字都不许写下去。
    let bad = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", other.to_string_lossy().as_ref())]);
    assert_eq!(bad.status, 400, "邻居的绝对路径必须仍被拒：{}", bad.body);
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "SENTINEL", "被拒的那一格绝不能已经写了文件");

    server.stop();
    remove_under_temp(&doc_dir);
}

/// `docs/05` P1-34 的第 ② 格（**相对带目录**启动）：`rscel edit target/…/doc/base.rscel`
/// 这一族是 2026-10-18 在机器上残留的 stress 服务命令行里实测到的真人用法。
/// 改前连**第一次**保存都过不去：`/api/initial` 把命令行那串相对字原样交回，前端回传时
/// 它被当成「相对写根的名字」再拼一遍写根 ⇒ 400，理由里那串目录套了两层。
#[test]
fn a_session_started_with_a_relative_document_saves_from_the_first_click() {
    // 夹具只能落在 cwd 的相对方向上（"相对启动"这件事本身要求的形状），temp 目录没法用
    // 相对路径引用；`../../target` 正是本仓库 gitignore 掉的那一层，收尾前再钉一遍它没跑偏。
    let cwd = std::env::current_dir().expect("集成测试的 cwd 就是包根");
    let repo_target = cwd.join("../../target").canonicalize().expect("仓库的 `target/` 必须在");
    let rel_dir = Path::new("../../target").join(format!("rscel-p134-relstart-{}-{}", std::process::id(), nanos()));
    let abs_dir = cwd.join(&rel_dir);
    std::fs::create_dir_all(abs_dir.join("doc")).expect("夹具目录要建得下去");
    let abs_doc = abs_dir.join("doc").join("named.rscel");
    std::fs::write(&abs_doc, P19_DOC).expect("夹具文档要落得下去");

    let server = start_server_with(EditOptions {
        file: Some(rel_dir.join("doc").join("named.rscel")),
        port: 0,
        workdir: None,
    });
    // 写根仍是命令行那份**字面**父目录（P1-9 的口径一个字没动），而它本身是相对的 —— 坑就在这。
    assert_eq!(server.session().workdir, rel_dir.join("doc"), "不给 --workdir 时写根就是文档的字面父目录");

    // 1. 页面唯一的路径来源必须交回绝对形状
    let initial = get(server.addr(), "/api/initial");
    assert_eq!(initial.status, 200, "{}", initial.body);
    let handed = extract_string(&initial.body, "file").expect("file 字段要在");
    assert!(Path::new(&handed).is_absolute(), "`/api/initial` 交回的必须是全路径，实测：{handed}");

    // 2. 原样 POST 回去 = 用户在页面上按下的第一次保存
    let first = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", handed.as_str())]);
    assert_eq!(first.status, 200, "相对启动的第一次保存必须落得下去：{}", first.body);
    let receipt = extract_string(&first.body, "file").expect("file 字段要在");
    // 3. 回执再原样 POST 一次 = 第二次按保存（改前 400 `绝对路径只允许启动时指定的文件`）
    let second = post_form(server.addr(), "/api/save", &[("source", P19_DOC), ("file", receipt.as_str())]);
    assert_eq!(second.status, 200, "第二次保存必须 200：{}", second.body);
    assert_eq!(extract_string(&second.body, "file").as_deref(), Some(receipt.as_str()), "两次要点同一个文件");

    // 落的必须是**那份文档本身**：两边都用真位置比，不让文案函数参与期望值
    assert_eq!(std::fs::read_to_string(&abs_doc).unwrap(), P19_DOC, "存的必须是启动的那份文档");
    assert_eq!(
        std::fs::canonicalize(&receipt).unwrap(),
        std::fs::canonicalize(&abs_doc).unwrap(),
        "回执那串位置与启动文档是同一个文件"
    );

    // 4. 同一族里的另一半：相对启动 ⇒ **写根也是相对的**，此时「另存一个新文件」落成的
    //    目标必须是全路径。回执交回 `save_target` 原样返回的那一串（= 相对写根 + 名字）时，
    //    它下一次回传就被当成"相对写根的名字"再拼一遍 ⇒ 同样 400，而且这一格连
    //    `last_saved` 都到不了（形状根本没进绝对路径那一支）。
    let as_new = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "brand_new.rscel")]);
    assert_eq!(as_new.status, 200, "文档旁边另存一个新文件必须允许：{}", as_new.body);
    let new_receipt = extract_string(&as_new.body, "file").expect("file 字段要在");
    assert!(Path::new(&new_receipt).is_absolute(), "另存的回执必须是全路径，实测：{new_receipt}");
    let again = post_form(server.addr(), "/api/save", &[("source", P19_DOC), ("file", new_receipt.as_str())]);
    assert_eq!(again.status, 200, "把另存回执原样回传要接着落得下去：{}", again.body);
    assert_eq!(std::fs::read_to_string(abs_dir.join("doc").join("brand_new.rscel")).unwrap(), P19_DOC,
        "写的就是写根直接下面那一份（`workdir` 相对时它拼出来的位置仍然由 canonical 判过）");

    server.stop();
    let real = abs_dir.canonicalize().expect("夹具目录还在");
    assert!(real.starts_with(&repo_target), "清理目标必须在仓库 `target/` 下面，收到 {}", real.display());
    let _ = std::fs::remove_dir_all(&real);
}

/// `docs/05` P1-35 的**数据侧**那一半（页面侧的静态闸门在
/// `the_page_asks_for_a_name_before_saving_an_unnamed_document`）：
/// 页面现在发出去的那个名字落在文档旁边，**启动文档一个字节都不动**；
/// 而 `file=""` 在**服务端**仍然 = 存回启动文档 —— 契约面本批一个字没改。
///
/// 为什么这条也算闸门：P1-35 修法唯一的取舍是"动前端还是动服务端"。谁要是图省事把服务端
/// 那一支改成「空串也拒」，第 3 步会当场红（`a_session_started_with_a_document_saves_next_to_that_document`
/// 的第 4 步也一起红）—— 那是 curl/脚本类客户端在用的登记契约，不是页面的便利。
#[test]
fn saving_under_a_new_name_leaves_the_start_document_alone() {
    let doc_dir = temp_dir_tagged("p135-named-save");
    let doc = doc_dir.join("named.rscel");
    std::fs::write(&doc, P19_DOC).expect("夹具文档要落得下去");
    let server = start_server_with(EditOptions { file: Some(doc.clone()), port: 0, workdir: None });

    // 1. 换了样例之后页面上发出去的形状：一个名字 ⇒ 新文件，文档原样
    let named = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "example.rscel")]);
    assert_eq!(named.status, 200, "{}", named.body);
    let new_file = doc_dir.join("example.rscel");
    assert_eq!(
        std::fs::read_to_string(&new_file).unwrap_or_else(|e| panic!("{} 必须是读得回来的真文件: {e}", new_file.display())),
        LEGAL,
        "新名字那份正文要落得下去"
    );
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), P19_DOC, "另存一个名字绝不能碰启动文档");

    // 2. 回执原样回传（P1-34 那条链）仍指同一个新文件，文档仍然原样
    let receipt = extract_string(&named.body, "file").expect("file 字段要在");
    assert_eq!(receipt, new_file.to_string_lossy(), "回执必须指到刚写出的那一个新文件");
    let again = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", receipt.as_str())]);
    assert_eq!(again.status, 200, "把新文件的回执原样再存一次要落得下去：{}", again.body);
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), P19_DOC, "第二次保存同样碰不到启动文档");

    // 3. 契约面未变：空串仍然覆盖启动文档 —— 这正是页面不再发它的原因（数据丢失形状，实测）
    let empty = post_form(server.addr(), "/api/save", &[("source", LEGAL), ("file", "")]);
    assert_eq!(empty.status, 200, "`file=\"\"` = 存回文档是 §15.10 的契约，本批没动服务端：{}", empty.body);
    assert_eq!(std::fs::read_to_string(&doc).unwrap(), LEGAL, "空串那一支的行为一字未改");
    assert_eq!(std::fs::read_to_string(&new_file).unwrap(), LEGAL, "上两步落成的新文件不受影响");

    server.stop();
    remove_under_temp(&doc_dir);
}

// ---------------------------------------------------------------- 来源边界（跨站拦截）

/// 为什么这一组是**硬边界**而不是提示：任何网页都能对 `127.0.0.1` 发**无预检**的表单
/// POST（`application/x-www-form-urlencoded` 在 CORS 简单请求白名单里），而
/// `/api/save` 往磁盘写文件、`/api/build` 会 rustc 编译**并运行请求方提交的代码**
/// （`extern rust{}` 是任意 Rust，含 unsafe）—— 没有这道拦截，访问一个恶意网页
/// 就等于把开发机的文件写 + 代码执行交出去。
#[test]
fn cross_origin_requests_get_403_and_never_reach_any_endpoint() {
    let server = start_server(None);
    let addr = server.addr();
    let port = server.port();
    let workdir = server.session().workdir.clone();

    // 1. 跨站 Origin 的 /api/save → 403，且**一个字节都不写**。
    let r = post_form_with_headers(
        addr,
        "/api/save",
        &[("source", LEGAL), ("file", "from_web.rscel")],
        &[("Origin", "http://evil.example")],
    );
    assert_eq!(r.status, 403, "跨站 Origin 的 /api/save 必须 403，实际 {}：{}", r.status, r.body);
    assert!(r.body.contains("Origin"), "403 要指名是来源问题：{}", r.body);
    assert!(!workdir.join("from_web.rscel").exists(), "被拒的请求绝不能已经写了文件");

    // 2. 跨站 Origin 的 /api/build → 403，而且**根本没起 rustc**
    //    （会话计数器只有 build_json 会自增，这条是"路由之前就拒了"的证据）。
    let b = post_form_with_headers(
        addr,
        "/api/build",
        &[("source", LEGAL), ("mode", "debug")],
        &[("Origin", "http://evil.example:80")],
    );
    assert_eq!(b.status, 403, "{}", b.body);
    assert_eq!(server.session().builds.load(Ordering::Relaxed), 0, "被拒的 build 不该真的编译过");

    // 3. `Origin: null`（file:// 页面与沙箱 iframe 发的正是它）→ 同样拒。
    let n = post_form_with_headers(
        addr,
        "/api/save",
        &[("source", LEGAL), ("file", "from_frame.rscel")],
        &[("Origin", "null")],
    );
    assert_eq!(n.status, 403, "Origin: null 必须拒（iframe / file:// 的形状）：{}", n.body);
    assert!(!workdir.join("from_frame.rscel").exists());

    // 4. 非回环 Host = DNS rebinding 的形状（连到 127.0.0.1 但 Host 留着攻击者域名），
    //    GET 也一并拒：页面本身被这样取走就没有意义。
    let rebinding = send(
        addr,
        b"GET / HTTP/1.1\r\nHost: evil.example:8421\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(rebinding.status, 403, "非回环 Host 必须 403：{}", rebinding.body);
    assert!(rebinding.body.contains("Host"), "要说清是 Host 问题：{}", rebinding.body);
    let post_rebinding = post_form_with_headers(
        addr,
        "/api/check",
        &[("source", LEGAL)],
        &[("Host", "127.0.0.1.evil.example")],
    );
    assert_eq!(post_rebinding.status, 403, "`127.0.0.1.evil.example` 这类后缀陷阱必须拒：{}", post_rebinding.body);

    // 5. 回环 Origin 的两种写法都放行（同源页面发的就是 `http://127.0.0.1:<port>`，
    //    用户手打 localhost 时是 `http://localhost:<port>`）。
    for origin in [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")] {
        let ok = post_form_with_headers(addr, "/api/check", &[("source", LEGAL)], &[("Origin", origin.as_str())]);
        assert_eq!(ok.status, 200, "回环 Origin {origin} 必须放行：{}", ok.body);
        assert!(ok.body.contains("\"errors\": 0"), "{}", ok.body);
    }

    // 6. 没有 Origin 的本机客户端（curl / 同源 GET）不能被挡住 —— 那是真实用法。
    let cli = post_form_with_headers(addr, "/api/check", &[("source", LEGAL)], &[]);
    assert_eq!(cli.status, 200, "无 Origin 的本机请求应照常服务：{}", cli.body);

    // 7. 缺 Host 的请求（HTTP/1.1 里 Host 必填）→ 拒，不落到路由。
    let no_host = send(addr, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert_eq!(no_host.status, 403, "缺 Host 必须拒：{}", no_host.body);

    // 服务仍然活着（跨站探测不该把连接线程带崩）。
    let alive = post_form(addr, "/api/check", &[("source", LEGAL)]);
    assert_eq!(alive.status, 200, "拒了这么多之后服务必须还在：{}", alive.body);
    server.stop();
    remove_under_temp(&workdir);
}

/// 页面与所有响应都拒绝被外站 iframe 内嵌：`X-Frame-Options: DENY`。
///
/// 为什么这一条和上面那组同属一个边界：恶意站点把编辑器**嵌进自己的 iframe** 时，
/// 框架内的页面与 API 是同源的，`Origin`/`Host` 全都合法，等于让用户在
/// 攻击者的页面里操作本机服务（点击劫持 / 诱导保存）。拒掉内嵌才闭环。
#[test]
fn every_response_refuses_framing() {
    let server = start_server(None);
    let page = get(server.addr(), "/");
    assert_eq!(page.status, 200);
    assert!(page.headers.to_ascii_lowercase().contains("x-frame-options: deny"), "{:?}", page.headers);
    let api = post_form(server.addr(), "/api/check", &[("source", LEGAL)]);
    assert!(api.headers.to_ascii_lowercase().contains("x-frame-options: deny"), "{:?}", api.headers);
    let missing = get(server.addr(), "/nope");
    assert!(missing.headers.to_ascii_lowercase().contains("x-frame-options: deny"), "{:?}", missing.headers);
    server.stop();
}

// ---------------------------------------------------------------- 传输层健壮性

#[test]
fn unknown_path_returns_json_404() {
    let server = start_server(None);
    let r = get(server.addr(), "/api/nope");
    assert_eq!(r.status, 405, "已知 /api/ 前缀但方法不对 → 405：{}", r.body);
    let r2 = get(server.addr(), "/definitely-not-here");
    assert_eq!(r2.status, 404);
    assert!(r2.body.contains("\"error\": \"not found\""), "{}", r2.body);
    assert!(r2.body.contains("\"hint\""), "404 要带可用端点提示：{}", r2.body);
    server.stop();
}

#[test]
fn malformed_requests_get_400_and_the_service_survives() {
    let server = start_server(None);
    let addr = server.addr();

    // 1. 没有 HTTP 版本的请求行
    let r = send(addr, b"GET /\r\n\r\n");
    assert_eq!(r.status, 400, "缺版本号的请求行必须 400：{}", r.body);
    // 2. 完全不是 HTTP 的垃圾字节
    let r = send(addr, b"HELLO WORLD\r\n\r\n");
    assert_eq!(r.status, 400, "{}", r.body);
    // 3. POST 不带 Content-Length（无法确定 body 边界）
    let r = send(addr, b"POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\nsource=abc");
    assert_eq!(r.status, 400, "POST 缺 Content-Length 必须 400：{}", r.body);
    // 4. Content-Length 超过 4 MiB 上限
    let r = send(addr, b"POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 99999999\r\n\r\n");
    assert_eq!(r.status, 400, "超长请求体必须 400：{}", r.body);
    assert!(r.body.contains("上限"), "要说明是上限问题：{}", r.body);
    // 5. body 不是合法 UTF-8（0xFF 不是任何 UTF-8 序列的开头）
    let body: &[u8] = b"source=\xff\xfe";
    let mut raw =
        format!("POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    raw.extend_from_slice(body);
    let r = send(addr, &raw);
    assert_eq!(r.status, 400, "非法 UTF-8 请求体必须 400 而不是 panic：{}", r.body);
    // 6. percent 序列坏掉（%E4%B8 截断的多字节）
    let r = post_form_raw(addr, "/api/check", "source=%E4%B8");
    assert_eq!(r.status, 400, "{}", r.body);

    // 服务还活着：正常请求继续应答（这条才是「单连接出错不带崩服务」的证据）。
    let alive = post_form(addr, "/api/check", &[("source", LEGAL)]);
    assert_eq!(alive.status, 200, "前面那些烂请求之后服务必须还能用：{}", alive.body);
    assert!(alive.body.contains("\"errors\": 0"));
    server.stop();
}

/// 直接发未编码的表单串（专门用来测畸形 percent 序列）。
fn post_form_raw(addr: SocketAddr, path: &str, body: &str) -> Reply {
    let raw = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    send(addr, raw.as_bytes())
}

/// **请求体上限必须是 4 MiB，不是 64 KiB**（模块头第 2 条边界）。
///
/// 这条测的是 P2-③c 查出来的确定性缺陷：旧 `read_request` 把**整条连接**（头部 + 请求体）
/// 包进 `take(MAX_HEADER_BYTES)`，于是 64 KiB 以上的源码在 `read_exact` 处拿到 EOF，
/// 端点收到的是「请求体读不完」→ 400。用户在编辑器里打开一份稍大的 `.rscel`
/// 点 build/save 看到的正是「点了没反应」——所以这里量的是**能不能真的到达端点**，
/// 用 `/api/save` 落盘字节逐字比对（截断会直接少字节），再用 `/api/check` 确认整份
/// 仍被当成一个合法程序。
#[test]
fn a_request_body_larger_than_the_header_cap_arrives_in_full() {
    let server = start_server(None);
    let addr = server.addr();
    let workdir = server.session().workdir.clone();

    // 填到 100 KiB：大于 64 KiB 的头部上限，小于 4 MiB 的请求体上限。
    // 用行注释填充，这样 `/api/check` 那一侧的期望仍是「0 error」。
    let mut src = LEGAL.to_string();
    while src.len() < 100 * 1024 {
        src.push_str("// 填充：真实项目的头注释与业务 Cell 很容易让源文件超过 64 KiB\n");
    }
    assert!(src.len() > 64 * 1024, "测试自己得先越过头部上限那一档，实际 {}", src.len());

    let saved = post_form(addr, "/api/save", &[("source", &src), ("file", "big.rscel")]);
    assert_eq!(saved.status, 200, "100 KiB 的源码必须能存，实际响应：{}", &saved.body[..saved.body.len().min(300)]);
    let written = std::fs::read(workdir.join("big.rscel")).expect("保存必须真的落盘");
    assert!(
        written == src.as_bytes(),
        "落盘内容必须与请求体逐字相等（少了就是请求体被头部上限截断）：写入 {} 字节 / 请求体 {} 字节",
        written.len(),
        src.len()
    );

    let checked = post_form(addr, "/api/check", &[("source", &src)]);
    assert_eq!(checked.status, 200, "同一条源文本走 check 也必须 200：{}", &checked.body[..checked.body.len().min(300)]);
    assert!(checked.body.contains("\"errors\": 0"), "整份源码必须当成一个合法程序：{}", &checked.body[..checked.body.len().min(300)]);

    server.stop();
    remove_under_temp(&workdir);
}

/// **回 400 之前要把客户端还在灌的请求字节排空**，否则那条 400 一个字都到不了客户端。
///
/// 机制（Winsock）：`closesocket()` 时若该 socket 的**接收缓冲区里还有未读数据**，
/// 连接是 **abortive close（发 RST）**而不是 FIN 四次挥手，而 RST 会把服务端已经写出去、
/// 客户端还没读走的响应字节一起作废。于是用户看到的是「点了 build 没反应」
/// （curl 的 `exit=56 Failure when receiving data from the peer`、浏览器 fetch 的网络错误），
/// 而本该解释原因的 400（「请求体超过上限」）从来没露出来过 —— 这正是 P2-③c 的症状形状。
#[test]
fn an_oversized_body_still_delivers_its_400() {
    let server = start_server(None);
    let addr = server.addr();

    // 手工客户端：写请求头（声明 5 MiB，超上限），再往 socket 里灌 1 MiB body。
    // 写失败不 assert —— 服务若在我们灌完之前就带着未读数据关了连接，写报错本身
    // 就是本条要抓的后果；判定只看**响应能不能完整读回来**。
    //
    // **必须是 1 MiB 这个量级**：本批改小过一轮（64 KiB），结果**把排空删掉测试也照样绿** ——
    // 那一版客户端发完就停下来读，抢在 RST 之前把响应读走了，判据变空。
    // 1 MiB 装不进内核缓冲，客户端必然还在发、服务端已经在关，这才是「带未读字节关闭」
    // 的真实形状。代价是本条因此对机器负载敏感（服务端排空只等 `DRAIN_IDLE` 那么久的
    // 空闲），实测该值 200 ms 在 12 个 CPU spinner 满载下 30/30 轮绿 —— 别把它缩到毫秒级。
    let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
    stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream
        .write_all(b"POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 5242880\r\nConnection: close\r\n\r\n")
        .expect("请求头必须写得出去");
    let chunk = vec![b'x'; 64 * 1024];
    let mut sent = 0usize;
    while sent < chunk.len() * 16 {
        if stream.write_all(&chunk).is_err() {
            break;
        }
        sent += chunk.len();
    }

    let mut buf = Vec::new();
    if let Err(e) = stream.read_to_end(&mut buf) {
        panic!(
            "排空未读请求字节之前关连接会把响应一起冲掉（客户端灌了 {} 字节、读到 {} 字节）：{e}",
            sent,
            buf.len()
        );
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    assert!(text.starts_with("HTTP/1.1 400"), "超长请求体必须回 400，客户端实际读到 {:?}（灌了 {} 字节）", &text[..text.len().min(120)], sent);
    assert!(text.contains("上限"), "400 要说明是上限问题：{text}");

    // 服务仍然活着（这条是本文件所有传输层用例的公共底线）。
    let alive = post_form(addr, "/api/check", &[("source", LEGAL)]);
    assert_eq!(alive.status, 200, "超长请求之后服务必须还能用：{}", alive.body);
    server.stop();
}

/// **body 晚一点到，也必须等得到** —— P2-③c 的根因形状。
///
/// 头部与请求体分成两段到达是常态（差几十微秒就够；本批先怀疑过 curl 的
/// `Expect: 100-continue`，实测 curl 8.21 对计时台那份 1301 字节的 body 不发这个头，
/// 所以窗口是分段本身）。旧实现里 `accept()` 出来的套接字**继承了监听套接字的非阻塞
/// 标志**（listener 设非阻塞是为了让 stop 标志能在一个轮询间隔内生效），于是
/// `set_read_timeout` 形同虚设：「此刻还没到 body」直接以 `WSAEWOULDBLOCK` 失败 →
/// 回 400 并关闭 → 客户端接着发的 body 撞上 RST → 连那条 400 都读不到。这就是上一批
/// 数到 4 次、却给不出归因的「连接被吞、服务端日志空白、服务还活着、重试有时成功」。
///
/// 本条把那个形状固定下来：只发头部 → 等 300 ms → 再发 body。撤掉
/// `serve_connection` 里的 `set_nonblocking(false)` 本条立刻红（实测红在读响应那一步），
/// 所以它测的正是那一行。
#[test]
fn a_body_that_arrives_late_is_still_read() {
    let server = start_server(None);
    let addr = server.addr();
    let body = form_request_body(&[("source", LEGAL)]);

    let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
    stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream
        .write_all(
            format!("POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
                .as_bytes(),
        )
        .expect("请求头必须写得出去");
    // 关键那 300 ms：头部已经读完，body 还在客户端手里。
    std::thread::sleep(Duration::from_millis(300));
    stream.write_all(body.as_bytes()).expect("body 必须写得出去（服务不该在这之前就关掉连接）");

    let r = read_reply(&mut stream);
    assert_eq!(r.status, 200, "晚到的 body 也要被等到，实际响应头：{:?}", r.headers);
    assert!(r.body.contains("\"errors\": 0"), "整份源文本必须真的读到了：{}", r.body);
    server.stop();
}

/// `Expect: 100-continue` 必须得到 interim 回应 —— docs/05 P2-③e。
///
/// 形状照 RFC 9110：客户端只发头部 + `Expect: 100-continue`，然后**等**一行
/// `HTTP/1.1 100 Continue`；等不到就按自己的 expect-100 超时才发体（实测 curl 8.21
/// 对 2 MiB 的 body 会发这个头，于是白等 **1.028 s** 才拿到 200）。
///
/// 本条把"等"这一侧固定下来：**收到 interim 之前一个 body 字节都不发**。所以撤掉
/// `read_request` 里那行 interim 写入，红点落在"等 interim"这一步并点名机制，
/// 而不是落在一个晚到的断言上。
#[test]
fn an_expect_100_continue_gets_an_interim_before_the_body_is_read() {
    let server = start_server(None);
    let addr = server.addr();
    let body = form_request_body(&[("source", LEGAL)]);

    let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
    // interim 这一段用短超时轮询：红的时候 3 s 就带名字失败，不用陪服务侧等满 15 s。
    stream.set_read_timeout(Some(INTERIM_POLL)).unwrap();
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream
        .write_all(
            format!(
                "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: 100-continue\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .as_bytes(),
        )
        .expect("请求头必须写得出去");

    let mut got: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 256];
    let deadline = std::time::Instant::now() + INTERIM_WAIT;
    loop {
        if String::from_utf8_lossy(&got).contains("\r\n\r\n") {
            break;
        }
        if std::time::Instant::now() >= deadline {
            panic!(
                "{INTERIM_WAIT:?} 内没有收到 interim 100 Continue（已读到 {:?}）。带 \
                 `Expect: 100-continue` 的客户端在收到 interim 之前不会发体，所以这一格是\
                 「服务端把 Expect 头当成了不存在」，不是慢。",
                String::from_utf8_lossy(&got)
            );
        }
        match stream.read(&mut chunk) {
            Ok(0) => panic!("服务端在收到 body 之前就把连接关了（已读到 {:?}）", String::from_utf8_lossy(&got)),
            Ok(n) => got.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => panic!("读 interim 失败: {e}"),
        }
    }
    // interim 必须**只**是那一行 + 空行：1xx 不许带 Content-Length，也不许掺进最终响应。
    assert_eq!(&got, b"HTTP/1.1 100 Continue\r\n\r\n", "interim 响应的字节必须逐字是那一行 + 空行");

    // interim 到手，现在才发 body（真实客户端的形状）。
    stream.write_all(body.as_bytes()).expect("收到 interim 之后 body 必须写得出去");
    stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).expect("读最终响应必须成功");
    got.extend_from_slice(&rest);
    let r = parse_reply(&got);
    assert_eq!(r.interim, vec!["HTTP/1.1 100 Continue".to_string()], "interim 要被收到、且只有一发");
    assert_eq!(r.status, 200, "最终响应不该被 interim 打断：{:?}", r.headers);
    assert!(r.body.contains("\"errors\": 0"), "整份源文本必须真的读到了：{}", r.body);
    server.stop();
}

/// **没被要求就不许发 interim**：`Expect` 头缺席时第一个状态行必须就是最终状态。
///
/// 上一条证「该回的时候要回」，这条证反面 —— 少了它，"每次都先写一行 100"也能过上一条。
/// 浏览器 `fetch` 会忽略 1xx，但脚本类客户端（按 Content-Length 读、或把第一行当结论的）
/// 会被多出来的那一行读歪，所以这一行不是"无所谓"。
#[test]
fn a_post_without_expect_gets_no_interim_response() {
    let server = start_server(None);
    let r = post_form(server.addr(), "/api/check", &[("source", LEGAL)]);
    assert!(r.interim.is_empty(), "没有 `Expect` 头就不该有 interim，实际 {:?}", r.interim);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("\"errors\": 0"), "{}", r.body);
    server.stop();
}

/// **要拒绝的请求不许先说"请发"**：声明体超过 4 MiB 且带 `Expect` 时，必须直接 400、
/// 且不写 interim（写了就等于让客户端把 5 MiB 灌完才知道被拒）。
#[test]
fn a_declared_oversized_body_with_expect_is_refused_without_an_interim() {
    let server = start_server(None);
    let mut stream = TcpStream::connect(server.addr()).expect("连接本地服务必须成功");
    stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream
        .write_all(
            b"POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: 100-continue\r\n\
              Content-Length: 5242880\r\nConnection: close\r\n\r\n",
        )
        .expect("请求头必须写得出去");
    let r = read_reply(&mut stream);
    assert_eq!(r.status, 400, "声明 5 MiB 超过 4 MiB 上限，该直接拒：{:?}", r.headers);
    assert!(r.interim.is_empty(), "超限的请求不许先回 interim 再拒，实际 {:?}", r.interim);
    assert!(r.body.contains("上限"), "400 要给出理由：{}", r.body);
    server.stop();
}

/// **未知期望令牌要换回 417，而且是在读那个体之前** —— docs/05 P3-7（2026-10-13 裁定取 (a)）。
///
/// 改前实测（HEAD 二进制，同一台、同一脚本）：`POST /api/check` + `Expect: 999-never` +
/// 一份合法小源 = **200 / errors: 0**，服务端对那个头什么都没说。RFC 9110 §10.1.1 要的是
/// 「满足不了的期望 ⇒ 417，且不读请求体」。
///
/// 本条把"不读体"这一半也钉住：客户端**只发头部、声明 body 长度、一个体字节都不发**。
/// 撤掉 `read_request` 里那一支 417 判定，服务端就卡在 `read_exact` 等永远不会来的 body，
/// 红点落在"3 s 内没等到任何响应"并点名机制，而不是落在一个晚到的状态码断言上。
#[test]
fn an_unknown_expectation_token_gets_417_before_the_body_is_read() {
    let server = start_server(None);
    let addr = server.addr();
    let body = form_request_body(&[("source", LEGAL)]);

    let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
    stream.set_read_timeout(Some(INTERIM_WAIT)).unwrap();
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream
        .write_all(
            format!(
                "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: 999-never\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .as_bytes(),
        )
        .expect("请求头必须写得出去");

    let mut raw: Vec<u8> = Vec::new();
    if let Err(e) = stream.read_to_end(&mut raw) {
        panic!(
            "{INTERIM_WAIT:?} 内没有收到任何响应（{e}）。未知期望令牌若被「假装没看见」，\
             服务端就会卡在 `read_exact` 等这个客户端永远不会发的 body —— 这一格要的是**立刻 417 且不读体**。"
        );
    }
    let r = parse_reply(&raw);
    assert_eq!(r.status, 417, "满足不了的期望该回 417，实际响应头：{:?}", r.headers);
    assert!(
        r.headers.lines().next().unwrap_or("").contains("Expectation Failed"),
        "状态行要带 reason phrase（`reason_phrase` 里那一档），实际 {:?}",
        r.headers.lines().next().unwrap_or("")
    );
    assert!(r.interim.is_empty(), "417 之前不许先说「请发」，实际 {:?}", r.interim);
    assert!(r.body.contains("999-never"), "417 要点名那个令牌：{}", r.body);
    assert!(r.body.contains("100-continue"), "417 要说清只实现了哪一个：{}", r.body);

    // 拒绝不许把这条连接的处理线程带走（本文件所有传输层用例的公共底线）。
    let alive = post_form(addr, "/api/check", &[("source", LEGAL)]);
    assert_eq!(alive.status, 200, "发出 417 之后服务必须还能用：{}", alive.body);
    server.stop();
}

/// **未知期望令牌与方法无关**：GET 没有体要等，但「假装没看见那个头」同样是错的。
///
/// 改前两格实测是 `GET /` → **200**、`GET /api/check` → **405**（`docs/05` P3-7 读数表），
/// 也就是未知令牌连「要不要读体」都没影响。判据挪到 POST 那一支里面（那是最容易写成的形状），
/// 本条立刻红在这两个状态码上。
#[test]
fn an_unknown_expectation_token_is_refused_on_get_too() {
    let server = start_server(None);
    let addr = server.addr();
    for path in ["/", "/api/check"] {
        let r = send(
            addr,
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: 999-never\r\nConnection: close\r\n\r\n").as_bytes(),
        );
        assert_eq!(r.status, 417, "GET {path} 带未知期望令牌该回 417（改前是 200 / 405），实际 {:?}", r.headers);
        assert!(r.interim.is_empty(), "GET 不该有 interim，实际 {:?}", r.interim);
        assert!(r.body.contains("999-never"), "要点名那个令牌：{}", r.body);
    }
    // 没有 `Expect` 头的形状一个字节都不许变（浏览器 `fetch` 就是这个形状，页面 200、
    // 方法判定仍归路由管）。
    assert_eq!(get(addr, "/").status, 200, "不带 Expect 时页面照常");
    let not_allowed = get(addr, "/api/check");
    assert_eq!(not_allowed.status, 405, "405 仍然是路由的事，不该被 417 抢走：{}", not_allowed.body);
    server.stop();
}

/// **掺一个未知令牌 = 整串都不成立**，而且两种写法都要判出来：同一行的逗号列表、
/// 以及两个 `Expect` 头（RFC 9110 §7.2 把后者视作逗号拼接）。都必须直接 417 **且不先回 interim**。
///
/// 这一格改前的读数最能说明「只认第一个令牌」错在哪：`Expect: 100-continue, 999-never`
/// 因为整串不等于 `100-continue`，服务端**不发 interim**，于是 curl 白等自己的
/// expect-100 超时 —— 实测 `time_total=1.0073 s` 才拿到 **200**。改后是 417，
/// 而那 1 秒本来就不该付（`docs/05` P3-7 关闭记录）。
/// 只读第一个头的实现会在这第二条写法上漏判（第二个期望整个不被看）。
#[test]
fn a_mixed_expectation_list_is_refused_without_an_interim() {
    let server = start_server(None);
    let addr = server.addr();
    let body = form_request_body(&[("source", LEGAL)]);
    for expect in ["100-continue, 999-never", "100-continue\r\nExpect: 999-never"] {
        let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
        stream.set_read_timeout(Some(INTERIM_WAIT)).unwrap();
        stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
        stream
            .write_all(
                format!(
                    "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: {expect}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .as_bytes(),
            )
            .expect("请求头必须写得出去");
        let mut raw: Vec<u8> = Vec::new();
        if let Err(e) = stream.read_to_end(&mut raw) {
            panic!(
                "`Expect: {expect:?}` 在 {INTERIM_WAIT:?} 内没等到最终响应（{e}）。要么是服务端先写了 \
                 interim 再去等那个永远不来的 body（那就是「先说请发再说别发」），要么是这串根本没被拆开判。"
            );
        }
        let r = parse_reply(&raw);
        assert_eq!(r.status, 417, "`Expect: {expect:?}` 里掺了未知令牌，整串都不成立：{:?}", r.headers);
        assert!(r.interim.is_empty(), "被拒的请求不许先说「请发」，实际 {:?}", r.interim);
    }
    server.stop();
}

/// **正例不许被新收紧的判据误伤**：`100-continue` 只要被认出来（混合大小写 + 首尾空白、
/// 尾随逗号产生的空段、期望名后面的 `;参数`），interim 那一行就还得照旧先写 —— P2-③e 不回退。
///
/// 为什么三种写法都要走完整流程而不只是断言"没 417"：判据从「整串 `eq_ignore_ascii_case`」
/// 换成了「拆成期望名列表再判」，这三格正是新拆法与旧写法**结论相同**的那三格；
/// 任何一处把空白、空段或参数算成未知令牌，这里会以"没等到 interim"红掉。
#[test]
fn an_oddly_written_100_continue_still_gets_its_interim() {
    let server = start_server(None);
    let addr = server.addr();
    for value in [" 100-Continue ", "100-continue,", "100-continue; x=1"] {
        let r = expect_interim_then_send_body(addr, value);
        assert_eq!(r.interim, vec!["HTTP/1.1 100 Continue".to_string()], "`Expect: {value:?}` 应恰好收到一发 interim");
        assert_eq!(r.status, 200, "interim 之后的最终响应不该被打断：{:?}", r.headers);
        assert!(r.body.contains("\"errors\": 0"), "整份源文本必须真的读到了：{}", r.body);
    }
    server.stop();
}

/// 按 RFC 9110 的形状走完一次带 `Expect` 的 POST：只发头部 → **等 interim** →
/// 收到才发体 → 读满最终响应。
///
/// 拆出来是因为上面那条要跑三种写法，而"等 interim"这一步的失败信息必须点名
/// 「服务端没把这串认成 100-continue」，不能退化成一次普通的读超时。
/// 判据（含「Content-Length 必须等于正文字节数」）与 `send` 同一套，走 [`parse_reply`]。
fn expect_interim_then_send_body(addr: SocketAddr, expect_value: &str) -> Reply {
    let body = form_request_body(&[("source", LEGAL)]);
    let mut stream = TcpStream::connect(addr).expect("连接本地服务必须成功");
    stream.set_read_timeout(Some(INTERIM_POLL)).unwrap();
    stream.set_write_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    stream
        .write_all(
            format!(
                "POST /api/check HTTP/1.1\r\nHost: 127.0.0.1\r\nExpect: {expect_value}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .as_bytes(),
        )
        .expect("请求头必须写得出去");

    let mut got: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 256];
    let deadline = std::time::Instant::now() + INTERIM_WAIT;
    loop {
        if String::from_utf8_lossy(&got).contains("\r\n\r\n") {
            break;
        }
        if std::time::Instant::now() >= deadline {
            panic!(
                "`Expect: {expect_value:?}` 在 {INTERIM_WAIT:?} 内没等到 interim（已读到 {:?}）。这一格是\
                 「服务端没把这串认成 100-continue」，不是慢。",
                String::from_utf8_lossy(&got)
            );
        }
        match stream.read(&mut chunk) {
            Ok(0) => panic!("服务端在收到 body 之前就关了连接（已读到 {:?}）", String::from_utf8_lossy(&got)),
            Ok(n) => got.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => panic!("读 interim 失败: {e}"),
        }
    }
    assert_eq!(&got, b"HTTP/1.1 100 Continue\r\n\r\n", "interim 必须逐字是那一行 + 空行（1xx 不许带 Content-Length）");

    stream.write_all(body.as_bytes()).expect("收到 interim 之后 body 必须写得出去");
    stream.set_read_timeout(Some(CLIENT_TIMEOUT)).unwrap();
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).expect("读最终响应必须成功");
    got.extend_from_slice(&rest);
    parse_reply(&got)
}

#[test]
fn source_endpoint_404s_before_any_build() {
    let server = start_server(None);
    let r = get(server.addr(), "/api/source?kind=rs");
    assert_eq!(r.status, 404, "没构建过就不该有产物：{}", r.body);
    assert!(r.body.contains("/api/build"), "404 要告诉用户先构建：{}", r.body);
    server.stop();
}

// ---------------------------------------------------------------- 端口与生命周期

/// 端口被占用时 `rscel edit` 必须退 3 且**不阻塞**（§4.1：参数/IO 错误 = 3）。
#[test]
fn occupied_port_exits_3_with_actionable_hint() {
    let busy = start_server(None);
    let port = busy.port().to_string();
    // run_edit 在绑定失败时立刻返回，不会进 accept 循环，所以这里不会挂。
    let code = rscel_cli::run(&["rscel".to_string(), "edit".to_string(), "--port".to_string(), port.clone()]);
    assert_eq!(code, 3, "端口 {port} 被占用应退 3");
    busy.stop();
}

/// 服务能被中断：stop() 后 accept 线程必须很快退出（不留后台进程）。
#[test]
fn server_stops_promptly_when_signalled() {
    let server = start_server(None);
    let addr = server.addr();
    // 先发一发确认服务确实在跑。
    assert_eq!(get(addr, "/").status, 200);
    let t0 = std::time::Instant::now();
    let mut owned = server;
    owned.wait(); // 置停止标志 + join accept 线程
    assert!(t0.elapsed() < Duration::from_secs(2), "accept 线程应在一个轮询间隔内退出，实际 {:?}", t0.elapsed());
    // 停服之后端口不再接受连接。
    assert!(TcpStream::connect(addr).is_err(), "停止后不该还能连上");
}

#[test]
fn concurrent_connections_are_served_independently() {
    // 每连接一条线程：两个连接同时半开（写完不读），第三条仍要被应答。
    let server = start_server(None);
    let addr = server.addr();
    let mut slow1 = TcpStream::connect(addr).unwrap();
    let mut slow2 = TcpStream::connect(addr).unwrap();
    slow1.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    slow2.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    // 不从 slow1/slow2 读：它们占着两条连接线程直到服务侧超时。
    let r = post_form(addr, "/api/check", &[("source", LEGAL)]);
    assert_eq!(r.status, 200, "占着不读的客户端不该拖死服务：{}", r.body);
    server.stop();
}

/// 编辑器页面上诊断码的**字母**必须取自 `/api/check` 的 `severity`，不许写死 `RSC-E`
/// （docs/05 P2-⑥，本批做 P2-⑤ 时实测到）。
///
/// 改前两处模板都写死 `RSC-E${String(d.code).padStart(3,"0")}`，于是同一条 W004 在浏览器
/// 里印成 **`RSC-E004`** —— 一个 §15.2 码表里根本不存在的码，而用户会照着它去那张表找 E004。
/// `api.rs::diag_json` 把 `severity` 单独发一个字段，注释里写的理由正是
/// 「W 级诊断不能靠码值猜前缀」；前端忽略它 = 把那条契约作废。
///
/// **为什么这里只能静态断言 HTML**：测试台零依赖，没有 JS 引擎能跑那段模板。所以这条把
/// 两半各钉一次 —— 资产里那两处模板确实读 `severity`（模板侧），以及同一条告警在真
/// `/api/check` 响应里确实是 `severity: warning` + 数字码 4（数据侧）。任何一半掉了这条都红。
#[test]
fn editor_page_takes_the_code_letter_from_severity() {
    let server = start_server(None);
    let page = get(server.addr(), "/");
    assert_eq!(page.status, 200);
    assert_eq!(
        count_occurrences(&page.body, "RSC-${d.severity===\"warning\"?\"W\":\"E\"}"),
        2,
        "两处诊断模板（诊断面板 + 节点详情）都要按 severity 出字母"
    );
    assert!(!page.body.contains("RSC-E${String(d.code)"), "字母不许再写死成 E");

    let src = "cell main;\nreceive();\nlet items: Vec<i64> = vec![1i64, 2i64];\nlet cfg = 7i64;\n\
               jump and w go with(cfg -> bogus) over items group g1;\njump sync g1;\nexit go with();\n\n\
               cell w;\nreceive(x: i64);\nexit go with();\n";
    let chk = post_form(server.addr(), "/api/check", &[("source", src)]);
    assert!(chk.body.contains("\"warnings\": 1"), "{}", chk.body);
    assert!(chk.body.contains("\"severity\": \"warning\""), "前端拿不到 warning 就只能猜: {}", chk.body);
    assert_eq!(extract_number(&chk.body, "code"), Some(4), "W004 的数字码是 4: {}", chk.body);
    server.stop();
}

/// `docs/05` P1-35 的**页面侧**闸门：「载入内置样例」之后按保存，页面**不许**再发 `file=""`。
///
/// 空串在服务端的定义是「存回启动时那个文件」（§15.10 登记的契约，curl/脚本类客户端在用），
/// 而 `#example` 的 change 处理器逐字写着 `state.file = null` —— 两半各被既有测试钉着，
/// 拼起来却是：换个样例、按一下保存，用户那份文档被样例正文整份替掉，没有确认也没有备份。
///
/// **为什么只能静态断言 HTML**：测试台零依赖、没有 JS 引擎能跑那段模板（同
/// `editor_page_takes_the_code_letter_from_severity` 的口径）。所以这里钉模板侧的四件事
/// —— 那一形消失、判据排在 POST **之前**、取消与空白名两条路各自 return、样例态标题栏提前写明
/// 代价；数据侧（服务端契约一字未改）在 `saving_under_a_new_name_leaves_the_start_document_alone`。
#[test]
fn the_page_asks_for_a_name_before_saving_an_unnamed_document() {
    let server = start_server(None);
    let page = get(server.addr(), "/");
    assert_eq!(page.status, 200);
    assert_eq!(js_guard::undefined_handler_references(&page.body), Vec::<String>::new(),
        "save() 与 #example 处理器引用了未声明标识符");

    // ① 那一形整个不许存在：不是"少发一次"，是一次都不许发
    assert_eq!(
        count_occurrences(&page.body, "file: state.file || \"\""),
        0,
        "页面仍会把空串发给 /api/save，而服务端对空串的定义就是「存回启动文档」"
    );
    // ② 问名字必须排在发请求之前 —— 判据排在写之后就没有备份可回了
    let ask = page.body.find("prompt(").expect("save() 要向用户要一个新文件名");
    let post = page.body.find("api(\"/api/save\"").expect("/api/save 的调用点要在");
    assert!(ask < post, "闸门排在 POST 之后就不可能零写入：ask={ask} post={post}");
    // ③ 取消（null）与只敲空白（`""` / 一串空格）两条路都要在 POST 之前退出
    assert_eq!(count_occurrences(&page.body, "if (!asked) return;"), 1, "取消那一条要在发请求之前退出");
    assert_eq!(count_occurrences(&page.body, "if (!dest) return;"), 1, "空白名那一条要在发请求之前退出");
    assert_eq!(count_occurrences(&page.body, "file: dest"), 1, "发出去的必须是刚要到那个名字");
    // ④ 样例处理器仍把 `state.file` 置空（那是"这份正文不属于任何文件"的正确表达），
    //    但标题栏必须同时写明保存的代价 —— 用户是在这一行决定按不按「保存」的
    assert_eq!(count_occurrences(&page.body, "state.file = null"), 1, "载入样例仍要把会话文件名置空");
    assert!(page.body.contains("未命名，保存要新文件名"), "标题栏要提前说清这一步会存成哪个文件");

    server.stop();
}

#[path = "support/js_guard.rs"]
mod js_guard;
