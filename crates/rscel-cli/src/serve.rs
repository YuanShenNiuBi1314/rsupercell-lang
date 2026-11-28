//! `rscel edit` 的本地 HTTP 服务（§16 + docs/05 P1 的安全边界）。
//!
//! ## 为什么是 std::net + 每连接一条线程
//!
//! 硬规约是零外部依赖，所以没有 hyper/axum/tokio 可用。这个服务的量级是
//! 「本机一个人开着编辑器」：每连接 `thread::spawn` + `Connection: close`
//! 足够，而且没有 keep-alive 状态机 / 连接池要维护 —— 出错面最小。
//!
//! **但 `/api/build` 在会话内是串行的**（docs/05 P2-⑩）：并发派发是别的端点的事，
//! 构建整条流水线握着一把 `Session` 级的锁（[`api::Session::build_slot`]），
//! 因为同一会话的两次构建选中同一个产物名、共用同一套中间文件。
//! 其余端点不受这把锁影响，不会排在构建后面。
//!
//! ## 四条必须守住的安全边界（docs/05 P1 原文要求 + 本批补齐的第 4 条）
//!
//! 1. **只绑 `127.0.0.1`**（`Ipv4Addr::LOCALHOST`），不是 `0.0.0.0`。这个服务能读写
//!    文件、能起 rustc 子进程，暴露到局域网等于把开发机交给同网段任何人。
//! 2. **请求体上限 4 MiB、请求头上限 64 KiB**，超限回 400，不 OOM、不 panic。
//! 3. **任何写文件的路径都要过 [`api::save_target`] 的白名单**（浏览器里任意页面
//!    都能对 127.0.0.1 发 POST，所以这条不是可选项）。
//! 4. **来源校验**：`Host` 必须是回环名，`Origin`（存在时）必须是回环来源，
//!    响应一律带 `X-Frame-Options: DENY`。第 1 条只挡住「别人直连」，挡不住浏览器：
//!    任何网页都能对 `127.0.0.1:8421` 发**无预检**的表单 POST
//!    （`application/x-www-form-urlencoded` 在 CORS 简单请求白名单里），而
//!    `/api/build` 会 rustc 编译并**运行请求方提交的代码**（`extern rust{}` 是任意
//!    Rust），`/api/save` 往磁盘写文件 —— 于是访问一个恶意页面就等于交出本机
//!    代码执行。三个方向各堵一处：非回环 `Origin` 挡跨站请求，非回环 `Host` 挡
//!    DNS rebinding（域名 TTL 过期后解析到 127.0.0.1，浏览器仍发攻击者域名的 Host），
//!    `DENY` 挡把编辑器嵌进别人 iframe 的**同源**形状（那时 Origin/Host 全都合法）。
//!
//! ## 单连接出错不能带崩服务
//!
//! accept 循环只负责收连接并派发；解析、路由、渲染都在那条连接的线程里做，
//! 路由外面还套了 `catch_unwind`：某个端点真 panic 时回 500，服务与其它连接照常。
//! accept 自身的临时错误（`WouldBlock` / `Interrupted` / 平台差异的
//! `NotConnected`）只多睡一轮，**绝不退出循环** —— 否则一次网络抖动就把编辑器打死。
//!
//! ## 「连接被吞」的三条根因（docs/05 P2-③c，2026-10-12 归因完成）
//!
//! 上一批的现象是：`/api/build` 偶尔整条连接没了 —— 客户端 `curl exit=56`、服务端日志
//! 空白、服务还活着、重试有时成功，于是只能数「重试成功几次」，归因不了。本批把三条
//! 独立的根因各自钉成一条回归测试（每条都做过单因素撤除实验，撤掉对应改动那条就红）：
//!
//! 1. **accepted 套接字继承了 listener 的非阻塞标志**（本服务把 listener 设成非阻塞是
//!    为了让 stop 标志在一个轮询间隔内生效）。于是 `set_read_timeout` 形同虚设，
//!    「body 这一刻还没到」直接以 `WSAEWOULDBLOCK` 失败 → 400 → 关闭 → 客户端接着发的
//!    body 撞 RST。头部与 body 分成两段到达是常态（差几十微秒就够），所以这一条
//!    天生是偶发的。修法见 [`serve_connection`]。
//!    （本批先怀疑过 `Expect: 100-continue`，**实测否掉**：curl 8.21 对计时台那份
//!    1301 字节的 body 根本不发这个头，见 `docs/05` P2-③c 的原始 `-v` 输出。）
//! 2. **64 KiB 的头部预算原先管到了请求体**：`BufReader::new(cloned.take(MAX_HEADER_BYTES))`
//!    把整条连接包进 `take`，于是模块头第 2 条边界承诺的 4 MiB 请求体上限从来没生效过。
//!    修法见 [`read_header_line`]（只取到换行为止，换行之后的字节留给请求体）。
//! 3. **带着未读请求字节关闭 = abortive close**：RST 把服务端刚写出去、客户端还没读走的
//!    响应一起作废，所以连「请求体超上限」那条 400 的理由都没露出来过。
//!    修法见 [`drain_pending`]。
//!
//! 另外两条**曾经静默**丢连接的路径现在各留一行日志（`accept()` 的非预期错误 = 连接已被
//! 操作系统丢掉；连接线程 `spawn` 失败 = 接进来了却没人服务）。它们不是上面三条里的任何
//! 一条，但把「有没有发生」变成可数的，下一批才不用再靠重试次数猜。

use crate::api::{self, Session};
use crate::json::{field, form_decode, form_get, Json};
use crate::BuildMode;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// 默认端口（docs/05 P1 与任务书里写的 8421）。
pub const DEFAULT_PORT: u16 = 8421;
/// 请求体上限：4 MiB。源码编辑器的单请求不该更大。
pub const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// 请求头（含请求行）上限。
const MAX_HEADER_BYTES: usize = 64 * 1024;
/// 单连接读超时：客户端连上不发数据不会把线程一直挂着。
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// 非阻塞 accept 的轮询间隔 —— 停止标志最多这么久就生效。
const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// 关闭前排空残留请求字节的**空闲**上限：客户端**停止**发送这么久之后就不再等它。
/// 只在「请求没读到底」那条路径上用，所以这个值只影响被拒请求（400 / 417）的耗时。
///
/// **一句被 2026-10-15 实测更正的旧说法**：这里曾写「正常畸形请求一次 `read` 就返回，
/// 不付任何延迟」。真话是**读不到残留也要等满这 200 ms** —— 被拒的 POST 其 body 往往
/// 已经被 `BufReader` 那几块 8 KiB 一起吞进用户态缓冲区（不在套接字里），于是
/// `drain_pending` 的第一次 `read` 直接超时。实测（同一台、同一脚本，两臂各一遍）：
/// 417 那一族**每一格都在 0.2 s 这一档**（连一个体字节都没有的 `GET /` 也是），
/// 而 200 那几格是 **0.004–0.022 s**；对照腿是**本批之前就存在**的那条 400
/// （声明 5 MiB 超限）**0.216 s** —— 同一档 ⇒ 这一档**不是 417 带来的**，
/// 是所有拒绝路径共有的。要不要按「套接字里到底有没有残留」分流是口径问题，
/// 两臂逐格读数与所用二进制的 sha1 都记在 `docs/05` **P2-⑮**，本批**没动**这个值。
///
/// 不能缩到毫秒级：回归用例里客户端在服务端关闭的过程中还在灌 1 MiB（正是要的形状），
/// 排空必须能跨过一次调度延迟。实测 200 ms 在 12 个 CPU spinner 满载下 30/30 轮绿。
const DRAIN_IDLE: Duration = Duration::from_millis(200);
/// 排空的上限。恶意客户端一直灌就在这里收手 —— 残留没读干意味着关闭是 abortive
/// （见 [`drain_pending`]），而那本来就是一个在攻击的人自己承担的代价。
const DRAIN_BUDGET: usize = 8 * 1024 * 1024;
/// 403 的固定提示：被来源边界拒掉的人**最可能**是自己（用户换了访问方式），
/// 所以消息里要说清合法的访问形状，而不是只复读一遍规则。
const LOCAL_ORIGIN_HINT: &str = "请用 http://127.0.0.1:<端口> 打开编辑器页面；命令行客户端请带 Host: 127.0.0.1";

/// `include_str!` 而不是运行时读文件：`rscel edit` 是单二进制交付，
/// 页面必须跟着二进制走，否则换个工作目录起服务就 404。
const EDITOR_HTML: &str = include_str!("../assets/editor.html");

/// `rscel edit` 的参数。
#[derive(Clone, Debug)]
pub struct EditOptions {
    /// 启动时打开的 `.rscel` 文件（同时是 `/api/save` 的白名单目标）。
    pub file: Option<PathBuf>,
    /// 监听端口（只作用于 127.0.0.1）。`0` = 让内核选端口（测试用）。
    pub port: u16,
    /// `/api/save` 的根目录。`None` = 带文件时取**该文件的父目录**、不带文件时取进程当前
    /// 工作目录（口径与理由在 `api::default_workdir`，`docs/05` P1-9 裁定 (a)）；
    /// 测试注入临时目录，这样「允许写」与「拒绝越界」两条分支都能真跑到，
    /// 而且不会往仓库里落文件。
    pub workdir: Option<PathBuf>,
}

impl Default for EditOptions {
    fn default() -> Self {
        EditOptions { file: None, port: DEFAULT_PORT, workdir: None }
    }
}

/// 显式 `--workdir` 的可用性判据（`docs/05` P1-9 裁定 (b)）：不是**已存在的目录**就给出理由。
///
/// 为什么排在起服务**之前**判：写根就是 `/api/save` 的白名单根，`save_target` 第一步要
/// canonicalize 它；目录不存在时每一次保存都回 400、理由是「规范化路径 … 失败」，
/// 用户看不出真正错的是启动命令。启动即点名比运行期每笔请求都报一次便宜。
///
/// 只管显式给的那一个：默认写根取自文档的父目录（`api::default_workdir`），文档读得进来
/// 就说明父目录在，不必再查一遍文件系统；读不进来会一路冒到 `Server::start` 的 `Err` 分支，
/// 同样退 3。
fn workdir_problem(dir: &Path) -> Option<String> {
    if dir.is_dir() {
        return None;
    }
    Some(format!(
        "--workdir `{}` 不是一个已存在的目录。写根必须已存在，且 `/api/save` 只写到它**直接**下面的 .rscel。",
        api::path_text(dir)
    ))
}

/// 启动横幅里那两行路径文本（`docs/05` P1-17：与 `/api/save` 的回执必须是**同一套**形状，
/// 用户是把这两行拼在一起抄的）。
///
/// 为什么拆成纯函数而不是端到端测：`run_edit` 打印完就 `server.block()`，
/// 端到端要起子进程再杀才拿得到 stdout；而这一条判据只是"印出去的字长什么样"，
/// 抽出来单测更便宜，也不会给门禁添一条依赖进程管理的用例。
fn edit_banner(session: &Session) -> String {
    match &session.file {
        Some(p) => format!(
            "  文档: {}   可写范围: 该文件 + {} 下的 .rscel",
            api::path_text(p),
            api::path_text(&session.workdir)
        ),
        None => format!(
            "  文档: <内置样例>   可写范围: {} 下的 .rscel",
            api::path_text(&session.workdir)
        ),
    }
}

/// 跑 `rscel edit`：绑定 → 打印地址 → 阻塞服务到进程结束。
///
/// 退出码（§4.1）：绑定失败（端口被占用 / 权限不足）/ 文件读不了 = IO 错误 → **3**，
/// 并且把「怎么腾出端口」写进消息，而不是一句 `Address already in use`。
pub fn run_edit(opts: &EditOptions) -> i32 {
    // 显式 `--workdir` 必须已存在（`docs/05` P1-9 裁定 (b)），判据本身在 [`workdir_problem`]。
    if let Some(w) = &opts.workdir {
        if let Some(why) = workdir_problem(w) {
            eprintln!("RSC: {why}");
            return 3;
        }
    }
    let mut server = match Server::start(opts) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("RSC: {}", bind_hint(&e, opts.port));
            return 3;
        }
    };
    println!("rscel 编辑器已就绪: http://127.0.0.1:{}  (Ctrl-C 退出)", server.port());
    println!("{}", edit_banner(&server.session()));
    server.block();
    0
}

/// 把 io::Error 翻译成**可操作**的提示（任务书对端口占用这条的硬要求）。
fn bind_hint(e: &std::io::Error, port: u16) -> String {
    if e.kind() == ErrorKind::AddrInUse {
        format!(
            "端口 {port} 已被占用（{e}）。两种解法：\n  1) 换端口：rscel edit --port {}\n  2) 先找出占用者再结束它：\n     Windows: netstat -ano | findstr :{port}   然后  taskkill /PID <pid> /F\n     Unix   : lsof -i :{port}  或  ss -ltnp | grep :{port}",
            port + 1
        )
    } else {
        format!("绑定 127.0.0.1:{port} 失败: {e}")
    }
}

// ---------------------------------------------------------------- 服务器

/// 已经起来的服务。`Drop` 置停止标志，accept 线程随后退出
/// （测试跑完断言就 drop，不留后台进程）。
pub struct Server {
    addr: SocketAddr,
    session: Arc<Session>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    /// 绑定并起 accept 线程。
    pub fn start(opts: &EditOptions) -> std::io::Result<Server> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, opts.port));
        let listener = TcpListener::bind(addr)?;
        // 非阻塞 accept 的唯一目的：让停止标志能在一个 POLL_INTERVAL 内生效，
        // 不需要「往自己端口再连一次」把主线程从 accept 里叫醒的花招。
        listener.set_nonblocking(true)?;
        let bound = listener.local_addr()?;
        let session = Arc::new(Session::new(opts.file.clone(), opts.workdir.clone())?);
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let flag = Arc::clone(&stop);
            let state = Arc::clone(&session);
            thread::spawn(move || accept_loop(listener, state, flag))
        };
        Ok(Server { addr: bound, session, stop, worker: Some(worker) })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// 会话（测试用得上：确认保存根目录、读回初始文档）。
    pub fn session(&self) -> Arc<Session> {
        Arc::clone(&self.session)
    }

    /// 只置停止标志（不 join）：可以在任何地方调。
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// 阻塞到 accept 线程结束 —— **真实 `rscel edit` 停在这里**。
    ///
    /// 为什么不设停止条件：零依赖下没有信号处理器（`ctrl-c` crate 是要禁的），
    /// 所以「一直服务，直到进程被 Ctrl-C / kill 终止」才是诚实的形状。
    /// join 而不是自旋睡眠：accept 线程万一自己结束了（例如平台差异导致的
    /// 绑定失效），命令行也该跟着返回，而不是变成一个「还在跑但没人接客」的僵尸。
    pub fn block(&mut self) {
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }

    /// 置停止标志并等 accept 线程退出（测试 / 受控关停用）。
    pub fn wait(&mut self) {
        self.stop();
        self.block();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // 只置标志、**不 join**：drop 可能发生在 panic 展开路径上，
        // 那里 join 会把「一个端点炸了」升级成「测试进程挂住」。
        self.stop();
    }
}

fn accept_loop(listener: TcpListener, session: Arc<Session>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let state = Arc::clone(&session);
                // 每连接一条线程，**不 join**：join 就把并发连接退化成串行，
                // 一个慢客户端（或者只连上不发数据的端口扫描）会卡住整个 accept。
                // spawn 失败（系统线程/地址空间耗尽）不该带走服务，所以这里不 panic；
                // 但**必须留一行**：连接已经接进来了却没人服务它，客户端那边的表现正是
                // docs/05 P2-③c 的「连接被吞、服务还活着」。静默丢返回值等于让下一批
                // 继续只能数「重试成功几次」。
                if let Err(e) = thread::Builder::new()
                    .name("rscel-edit-conn".to_string())
                    .spawn(move || {
                        if let Err(e) = serve_connection(stream, &state) {
                            // 对端提前断开是常态（浏览器预连接、curl -v 探活都会这样），
                            // 只留一行，不打断服务也不刷屏。
                            eprintln!("rscel edit: 连接结束: {e}");
                        }
                    })
                {
                    eprintln!(
                        "rscel edit: 连接线程起不来，这条连接没人服务（客户端会看到网络错误）: {e} raw={:?}",
                        e.raw_os_error()
                    );
                }
            }
            Err(e) => {
                // WouldBlock 是预期路径（非阻塞 accept 每 POLL_INTERVAL 问一次）；
                // 其余错误同样只睡一轮，绝不 break。非预期的那几种**要留痕**：
                // accept 报错时那条连接已被操作系统丢掉（`WSAEMFILE` / `WSAECONNRESET`
                // 这类），客户端那边同样是「连接被吞」。刷屏上限由 POLL_INTERVAL 决定
                // （每轮至少睡 20ms），而这一行的信息量正是归因需要的。
                if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::NotConnected) {
                    eprintln!(
                        "rscel edit: accept 失败，这条连接已被系统丢弃: {e} raw={:?}",
                        e.raw_os_error()
                    );
                }
                thread::sleep(POLL_INTERVAL);
            }
        }
    }
}

// ---------------------------------------------------------------- 连接处理

/// 一条连接的完整生命周期。返回 `Err` 只表示 socket 本身坏了（对端提前关闭等），
/// 调用方忽略即可 —— 服务必须继续。
fn serve_connection(mut stream: TcpStream, session: &Session) -> std::io::Result<()> {
    // **必须显式切回阻塞模式**。`accept()` 出来的 socket 在 Windows 上继承监听套接字的
    // 非阻塞标志（本服务把 listener 设成非阻塞是为了让 stop 标志在一个轮询间隔内生效），
    // 后果是 `set_read_timeout` 形同虚设 —— 读到「暂时还没到」的字节位置时 `recv` 直接给
    // `WSAEWOULDBLOCK`。插桩实测：排空函数在读到 385113 字节后 **490µs** 拿到
    // `os error 10035 (WouldBlock)`，而当时设的超时是 200 ms。
    //
    // 客户端侧的真实后果就是 docs/05 P2-③c 那条「连接被吞」：只要请求体**没有在服务端
    // 读的那一刻全部到达**（头部与 body 分两段到达是常态，差几十微秒就够；本批先怀疑过
    // curl 的 `Expect: 100-continue`，实测 curl 8.21 对计时台 1301 字节的 body 不发这个头，
    // 所以窗口是分段本身而不是那 1 秒 —— 但那 1 秒对 >1 MiB 的 body 是真会白等的，
    // 现在由 [`read_request`] 回 interim 100 解决，见 docs/05 P2-③e），
    // `read_exact` 立刻失败 → 回 400 并关闭 →
    // 客户端接着发的 body 撞上 RST → **那条 400 也一起读不到了**。服务端日志于是空白、
    // 服务还活着、重试有时成功（这一串是竞态，谁先到就跑哪条），而用户看到的是「点了 build 没反应」。
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let req = match read_request(&mut stream) {
        Ok(r) => r,
        Err(rej) => {
            // 头部读完之前的拒绝按**自带的那个状态码**回（JSON 里带理由），绝不 unwrap / 不 panic：
            // 畸形请求是 400，而 `Expect` 里有本服务满足不了的期望是 417（docs/05 P3-7）。
            // 417 这一支和 400 共用「先排空再关」那一步，因为按 RFC 它**没读过那个体**：
            // 客户端很可能正在灌 body，带着残留关闭就是 abortive close（见 [`drain_pending`]），
            // 结果就是 P2-③c 那一格「客户端什么都没读到」。
            let body = Json::object(vec![field("error", Json::text(&rej.reason))]).to_pretty();
            // 这条路径**没有把请求读到底**（超上限、Content-Length 对不上、头畸形、期望不成立），
            // 接收缓冲区里通常还压着客户端继续灌的字节。带着残留关闭是 abortive close，
            // RST 会把刚写的这条响应一起冲掉 —— 客户端只看到一个网络错误。
            drain_pending(&mut stream);
            return respond(&mut stream, rej.status, "application/json; charset=utf-8", body.as_bytes());
        }
    };
    // 来源边界在路由**之前**：被拒的请求不该碰到任何端点的副作用（写文件 / 起 rustc）。
    // 放在解析之后是为了让畸形请求继续拿到 400（那是"请求写错了"，不是"你不许用"）。
    let resp = match guard_local(&req) {
        Err(msg) => Response::json(
            403,
            Json::object(vec![field("error", Json::text(&msg)), field("hint", Json::text(LOCAL_ORIGIN_HINT))]),
        ),
        Ok(()) => route_with_isolation(&req, session),
    };
    respond(&mut stream, resp.status, &resp.content_type, &resp.body)
}

/// 路由 + panic 隔离：单条连接的 panic 只回 500，不带崩服务（`catch_unwind` 在这里）。
fn route_with_isolation(req: &Request, session: &Session) -> Response {
    match panic::catch_unwind(AssertUnwindSafe(|| route(req, session))) {
        Ok(r) => r,
        Err(_) => Response::text(500, "RSC: 端点处理时 panic（已隔离，服务继续运行）\n"),
    }
}

struct Response {
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

impl Response {
    fn json(status: u16, v: Json) -> Response {
        Response { status, content_type: "application/json; charset=utf-8".to_string(), body: v.to_pretty().into_bytes() }
    }

    fn text(status: u16, s: &str) -> Response {
        Response { status, content_type: "text/plain; charset=utf-8".to_string(), body: s.as_bytes().to_vec() }
    }

    fn error(msg: impl Into<String>) -> Response {
        Response::json(400, Json::object(vec![field("error", Json::text(&msg.into()))]))
    }
}

/// 一个解析完的请求。
///
/// 头部里只留**来源边界用得到的两个**（`host` / `origin`，见 [`guard_local`]），
/// 其余解析完就丢：留着没人读的字段，下次改路由时就会有人以为它能用。
/// `Content-Length` 与 `Expect` 同理 —— 它们在 [`read_request`] 内部消费掉了
/// （后者决定要不要先回一行 interim 100，或在期望满足不了时直接 417；两支都不参与路由）。
#[derive(Clone, Debug)]
struct Request {
    method: String,
    /// 去掉 query 的路径。
    path: String,
    query: Vec<(String, String)>,
    body: Vec<u8>,
    /// `Host:` 头的值；HTTP/1.1 必填，缺失按**非法来源**处理。
    host: Option<String>,
    /// `Origin:` 头的值。浏览器只在跨源/POST 时发，所以 `None` 是合法形状
    /// （curl、同源 GET），而**存在但非回环**一定是别人家的页面。
    origin: Option<String>,
}

/// **读完头部之前**就该给出的拒绝：状态码 + 给用户的理由。
///
/// 为什么错误类型不再是 `String`：`Expect` 里出现满足不了的期望令牌时，RFC 9110 §10.1.1
/// 要的是 **417**，而 [`serve_connection`] 过去把 `read_request` 的每条失败都固定渲染成 400。
/// 默认那两支（[`Rejected::bad`] 与 `From<String>`）就是「其余解析失败一律 400」这条
/// 既有契约的落点 —— 只有明确带状态码的那一支才是例外，新增例外时不会顺手改掉别的。
struct Rejected {
    status: u16,
    reason: String,
}

impl Rejected {
    /// 畸形请求：400 + 理由（`JSON` 里带，见 [`serve_connection`]）。
    fn bad(msg: impl Into<String>) -> Rejected {
        Rejected { status: 400, reason: msg.into() }
    }
}

impl From<String> for Rejected {
    fn from(reason: String) -> Rejected {
        Rejected { status: 400, reason }
    }
}

fn read_request(stream: &mut TcpStream) -> Result<Request, Rejected> {
    // 头部的 64 KiB 预算**只作用于头部**。旧写法是
    // `BufReader::new(cloned.take(MAX_HEADER_BYTES))`，而那个 `take` 管的是整条连接，
    // 于是请求体也只能读到 64 KiB：实测一份 100 KiB 的源码（表单编码后 273 KiB）
    // POST 上来直接 400「读请求体失败（声明 273743 字节）」—— 模块头第 2 条边界承诺的
    // 4 MiB 请求体上限从来没生效过，编辑器里打开稍大的 `.rscel` 就是「点了没反应」。
    // 单行的内存仍然有界：[`read_header_line`] 逐块取到换行为止，取满预算就拒绝。
    // 头部预算用完仍没有换行就是超限。这里**不**给 socket 再设一次阻塞模式：
    // `try_clone` 得到的是同一个套接字对象的另一个句柄，模式由 [`serve_connection`] 设过。
    let cloned = stream.try_clone().map_err(|e| format!("clone socket 失败: {e}"))?;
    let mut reader = BufReader::new(cloned);

    // `used` = 已经吃掉的头部预算（请求行也在内，与旧实现的 `total` 同口径）。
    let mut used = 0usize;
    let request_line = match read_header_line(&mut reader, MAX_HEADER_BYTES).map_err(|e| format!("读请求行失败: {e}"))? {
        HeaderLine::Found { text, bytes } => {
            used += bytes;
            text
        }
        HeaderLine::Closed => return Err(Rejected::bad("连接被关闭，没有收到请求行")),
        HeaderLine::OverBudget => return Err(Rejected::bad(format!("请求头超过 {MAX_HEADER_BYTES} 字节上限"))),
    };
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let target = parts.next().unwrap_or("").to_string();
    let version = parts.next().unwrap_or("");
    if method.is_empty() || target.is_empty() {
        return Err(Rejected::bad(format!("请求行不完整: {request_line:?}")));
    }
    if !version.starts_with("HTTP/") {
        return Err(Rejected::bad("请求行缺少 HTTP 版本"));
    }

    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        // 每一行只剩 `MAX_HEADER_BYTES - used` 这么多彩头：读满还没有换行就是超限。
        let h = match read_header_line(&mut reader, MAX_HEADER_BYTES - used).map_err(|e| format!("读请求头失败: {e}"))? {
            HeaderLine::Found { text, bytes } => {
                used += bytes;
                text
            }
            // 头部没写完就 EOF（只发了请求行）：缺头就缺头，不 hang 也不 panic。
            HeaderLine::Closed => return Err(Rejected::bad("请求头缺失（读到空行之前连接就结束了）")),
            HeaderLine::OverBudget => return Err(Rejected::bad(format!("请求头超过 {MAX_HEADER_BYTES} 字节上限"))),
        };
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':').ok_or_else(|| format!("请求头行缺少冒号: {h:?}"))?;
        headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }

    // **期望令牌在任何读体动作之前判定**（docs/05 P3-7，2026-10-13 裁定取 (a)）。
    // RFC 9110 §10.1.1：请求里有任何本服务满足不了的期望 ⇒ 417，而且**不去读那个体**——
    // 417 的语义就是「你别发」。排在 `Content-Length` 那三道拒绝**之前**是有意的：
    // 期望不成立时整个请求作废，声明长度对不对已经无所谓（改前这一格回的是 400，
    // 两臂逐格读数在 docs/05 P3-7 的关闭记录里）。GET 同样要判：GET 没有体要等，
    // 但「服务端假装没看见这个头」在哪个方法上都是错的（改前 `GET /` + 未知令牌是 200）。
    let expectations = expectation_names(&headers);
    if let Some(unknown) = expectations.iter().map(String::as_str).find(|name| *name != SUPPORTED_EXPECTATION) {
        return Err(Rejected {
            status: 417,
            reason: format!(
                "不支持的 `Expect` 期望 `{unknown}`：本服务只实现 `{SUPPORTED_EXPECTATION}`（RFC 9110 §10.1.1 对满足不了的期望回 417，且不读请求体）"
            ),
        });
    }

    let mut body = Vec::new();
    let host = header_value(&headers, "host");
    let origin = header_value(&headers, "origin");
    if method == "POST" {
        let len_str = headers
            .iter()
            .find(|(k, _)| k == "content-length")
            .map(|(_, v)| v.clone())
            .ok_or_else(|| "POST 缺少 Content-Length（无法确定请求体长度）".to_string())?;
        let len: usize = len_str.trim().parse().map_err(|_| format!("Content-Length 非法: {len_str:?}"))?;
        if len > MAX_BODY_BYTES {
            return Err(Rejected::bad(format!("请求体 {len} 字节，超过 {MAX_BODY_BYTES} 字节上限")));
        }
        // 4 MiB 一次性分配是有意的：上限已经卡死，与其做流式拼接的多状态机，
        // 不如一次到位 —— 但要夹在 `MAX_BODY_BYTES` 内，不接受声明值 > 上限。
        body = vec![0u8; len];
        // **回 interim 100 的位置在 `read_exact` 之前**（docs/05 P2-③e）：带
        // `Expect: 100-continue` 的客户端按 RFC 9110 等到自己的 expect-100 超时才敢发体，
        // 实测 curl 8.21 对 2 MiB 的 body 发这个头、于是白等 1.028 s 才拿到 200。
        // 上面三道拒绝（缺 `Content-Length` / 声明值非法 / 超过上限）都在这一行**之前**
        // 就 `return Err`，所以它们不会先说「请发」再说「别发」—— 那等于让客户端把整个
        // body 灌完才收到 400。未知期望令牌那一格现在也在这三道**之前**回 417，
        // 同样不会先说「请发」；仍然只有客户端真的举了 `100-continue` 才回 interim，
        // 空值 `Expect: ` 与别的期望都不算（多发一行 1xx 会把脚本类客户端读歪）。
        if expectations.iter().any(|name| name == SUPPORTED_EXPECTATION) {
            stream
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                .and_then(|_| stream.flush())
                .map_err(|e| format!("回 100 Continue 失败（对端已不可写？）: {e}"))?;
        }
        // 走 `reader` 而不是裸 socket：`BufReader` 里可能已经装着 body 的开头
        // （读头部那几块 8 KiB 会把 body 一起带进来）。`read_exact` 只消费声明的
        // 字节数，客户端多发的那几个字节留在**内核**缓冲区里，由 `drain_pending` 收尾。
        reader.read_exact(&mut body).map_err(|e| format!("读请求体失败（声明 {len} 字节）: {e}"))?;
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), form_decode(q).map_err(|e| format!("query 解码失败: {e}"))?),
        None => (target.clone(), Vec::new()),
    };
    if path.contains('\0') {
        return Err(Rejected::bad("路径含 NUL 字符"));
    }
    Ok(Request { method, path, query, body, host, origin })
}

/// 一条头部行的读取结果。
enum HeaderLine {
    /// 读到完整一行：`text` 不含行尾换行，`bytes` **含**（预算按线上真实字节数记）。
    Found { text: String, bytes: usize },
    /// 换行之前对端就关闭了。
    Closed,
    /// 预算用尽仍没有换行 —— 请求头超限。
    OverBudget,
}

/// 读一行，**最多只从 `reader` 消费 `budget` 字节**。
///
/// 为什么自己写而不用 `BufRead::read_line`：给它限内存的常规做法是把 socket 包进
/// `take(budget)`，而那个 `take` 会连带管住后面的**请求体**（本批修掉的正是这条）。
/// 这里用 `fill_buf` / `consume`，只取到第一个换行为止，**换行之后的字节原样留在
/// `BufReader` 的缓冲区**里，读请求体时一个都不会少。
fn read_header_line<R: BufRead>(reader: &mut R, budget: usize) -> std::io::Result<HeaderLine> {
    let mut acc: Vec<u8> = Vec::new();
    loop {
        if acc.len() >= budget {
            return Ok(HeaderLine::OverBudget);
        }
        let taken = {
            let buf = reader.fill_buf()?;
            // 只取换行（含）之前那一段，并且不超过剩余预算。
            let upto = buf.iter().position(|&b| b == b'\n').map_or(buf.len(), |p| p + 1);
            let take = upto.min(budget - acc.len());
            if take > 0 {
                acc.extend_from_slice(&buf[..take]);
            }
            take
        };
        if taken == 0 {
            // `fill_buf` 给空 = 对端关闭（超时与断链是 `Err`，从上面的 `?` 走）。
            return Ok(HeaderLine::Closed);
        }
        reader.consume(taken);
        if acc.ends_with(b"\n") {
            break;
        }
    }
    let bytes = acc.len();
    let text = std::str::from_utf8(&acc)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
        .trim_end_matches(['\r', '\n'])
        .to_string();
    Ok(HeaderLine::Found { text, bytes })
}

/// 把接收缓冲区里**还没读走的请求字节**读干（丢掉即可），然后再关连接。
///
/// Winsock 的关闭语义：`closesocket()` 时该 socket 的接收缓冲区里还有未读数据，
/// 这条连接走的是 **abortive close（发 RST）**而不是 FIN 挥手，而 RST 会把服务端
/// 已经写出去、客户端还没读走的响应字节一起作废。用户侧的表现就是 docs/05 P2-③c
/// 记的那条：「点了 build 没反应」—— curl `exit=56 Failure when receiving data
/// from the peer`、浏览器 fetch 一个网络错误，而服务**还活着**（所以连进程级报警
/// 都没有）。本批的回归实测：没有这一步时客户端**读到 0 字节** + `os error 10053`，
/// 因为服务端是在客户端还在灌 body 的过程中关的连接。
///
/// 每次 `read` 都带 [`DRAIN_IDLE`] 超时：客户端**停止**发送这么久就收手（正常畸形
/// 请求一次 `read` 就返回，不付延迟）；还在持续上传的按块丢到 [`DRAIN_BUDGET`]。
fn drain_pending(stream: &mut TcpStream) {
    let _ = stream.set_read_timeout(Some(DRAIN_IDLE));
    let mut buf = [0u8; 16 * 1024];
    let mut drained = 0usize;
    while drained < DRAIN_BUDGET {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => drained += n,
            // 超时 / 对端重置 / 其它错误：没有更多可读了，收手。
            Err(_) => break,
        }
    }
}

/// 取头部值（`headers` 里的键已经小写化）。
fn header_value(headers: &[(String, String)], name: &str) -> Option<String> {
    headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
}

/// 本服务唯一实现的 `Expect` 期望（RFC 9110 §10.1.1 里唯一标准化的那一个）。
const SUPPORTED_EXPECTATION: &str = "100-continue";

/// `Expect` 头里的**期望名**列表，全部小写、已去空白。
///
/// 语法照 RFC 9110 §10.1.1 / §7.2 两条：
/// - 值是逗号分隔的期望列表，每个期望是「令牌 + 可选的 `;参数`」，所以期望名切在**第一个
///   `;` 之前**。切 `=` 是错的：参数值里合法地可以再出现 `=`（`ext-name "=" ext-value`
///   与 iri-ref），切出来的那一段就不再是名字。名字对不上 `100-continue` ⇒ 未知期望 ⇒ 417，
///   于是连 `Expect: foo=bar` 这种不合语法的写法也被拒 —— 那是保守的一侧。
/// - 同一请求可以有**多个** `Expect` 头，语义等价于逗号拼接（§7.2）。只看第一行会漏掉
///   `Expect: 100-continue` + `Expect: 999-never` 那一格：第二个期望整个不被判，
///   服务就对着「客户端明确要求过别的东西」的请求照常处理。
///
/// 空段（`Expect: `、`Expect: 100-continue,`）不产生期望名：**没有期望就没什么可失败的**，
/// 所以那几格既不 417 也不回 interim。
fn expectation_names(headers: &[(String, String)]) -> Vec<String> {
    headers
        .iter()
        .filter(|(k, _)| k == "expect")
        .flat_map(|(_, v)| v.split(','))
        .map(|segment| segment.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect()
}

// ---------------------------------------------------------------- 来源边界

/// 路由**之前**的来源校验：不合格回 403，端点一个都不碰
/// （所以被拒的请求既不写文件，也不起 rustc —— 这是集成测试里用构建计数器钉住的事实）。
///
/// 两个头各自挡一种形状，缺一不可：
/// - `Host` 非回环 → **DNS rebinding**：攻击者的域名 TTL 过期后解析成 `127.0.0.1`，
///   浏览器把「访问 evil.example」的流量真的打到本机服务上，但 `Host` 仍是 evil.example。
///   只绑回环挡不住这一种，因为只有浏览器自己知道它连的是谁。
/// - `Origin` 非回环（含 `null`）→ 别人家的页面发的跨站请求。`null` 也拒：
///   它是 `file://` 页面和沙箱 iframe 的 Origin，而这两种页面**本来就读不到**
///   我们的响应（没有 CORS），放行只会留下「能触发副作用、拿不到结果」的攻击面。
/// - 两个头都合法但请求来自 iframe：那与 API 同源，头层面分辨不出来，
///   由 [`respond`] 里的 `X-Frame-Options: DENY` 拒掉内嵌。
fn guard_local(req: &Request) -> Result<(), String> {
    let host = req.host.as_deref().ok_or_else(|| {
        "缺少 Host 头：HTTP/1.1 必填，本服务只认明确指向回环地址的请求".to_string()
    })?;
    if !is_loopback_host(host_of_authority(host)) {
        return Err(format!(
            "Host `{host}` 不是回环地址：本服务只接受 127.0.0.1 / localhost / [::1]（防 DNS rebinding）"
        ));
    }
    if let Some(origin) = &req.origin {
        let loopback = origin_host(origin).map(is_loopback_host).unwrap_or(false);
        if !loopback {
            return Err(format!(
                "Origin `{origin}` 不是本机来源：跨站页面不能驱动本服务（/api/save 会写文件，/api/build 会编译并运行提交的代码）"
            ));
        }
    }
    Ok(())
}

/// 从 `Host` 这类 authority 里取出主机名，去掉端口、保留 IPv6 的括号内容。
///
/// 端口部分只在「恰好一个冒号且冒号后面全是数字」时才剥：`::1`（裸 IPv6）有两个
/// 以上冒号，`127.0.0.1:abc`（畸形）后缀不是数字 —— 两种都按整串处理，
/// 于是必然落进白名单之外，而不是被误当成合法主机。
fn host_of_authority(raw: &str) -> &str {
    let s = raw.trim();
    if let Some(bracket_end) = s.find(']') {
        // `[::1]:8421` → `[::1]`
        return &s[..=bracket_end];
    }
    match s.rfind(':') {
        // 冒号后面全是数字、且前面没有别的冒号 → 那才是端口分隔符。
        Some(i) if s[i + 1..].bytes().all(|b| b.is_ascii_digit()) && !s[..i].contains(':') => &s[..i],
        _ => s,
    }
}

/// `Origin` 头 → 主机名。没有 `scheme://` 的一律 `None`（`null` 就是这么被拒的）。
fn origin_host(origin: &str) -> Option<&str> {
    let (_, rest) = origin.split_once("://")?;
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    Some(host_of_authority(authority))
}

/// 主机名是否是回环。判断按**整串精确匹配**，不做前缀/包含比较：
/// `127.0.0.1.evil.example`、`localhost.evil.example`、`evil.localhost` 用
/// `starts_with` / `contains` 都会被放行，而那正是这类白名单最常见的写法错误。
fn is_loopback_host(raw: &str) -> bool {
    let h = raw.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if h == "localhost" || h == "::1" {
        return true;
    }
    // `127.0.0.0/8` 整段都是回环（Windows 与 Linux 都把 127.x 路由回本机），
    // 所以用户手打 `127.0.0.2:8421` 也算本机；但必须**逐段**是合法八位组。
    let mut parts = h.split('.');
    let (Some(a), Some(b), Some(c), Some(d), None) = (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    a == "127" && [b, c, d].iter().all(|p| is_octet(p))
}

/// 合法 IPv4 八位组：1–3 位数字且 ≤ 255（`0` 允许，`127.0.0.0/8` 的定义如此）。
fn is_octet(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 3
        && part.bytes().all(|b| b.is_ascii_digit())
        && part.parse::<u16>().map(|v| v <= 255).unwrap_or(false)
}

fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    // **每个响应都带 Content-Length**：缺它前端的 fetch 会一直等流结束
    // （我们回的是 Connection: close，浏览器要等 socket 关掉才认 body 完整）。
    //
    // `X-Frame-Options: DENY` 给**所有**响应而不是只给页面：来源边界靠 `Origin`/`Host`
    // 两个头，而「别人家的页面把编辑器嵌成 iframe」时那两个头全都是同源的合法值 ——
    // 只有拒绝内嵌才堵得住这条路（详见模块头的第 4 条边界）。
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\n\
         Connection: close\r\nCache-Control: no-store\r\nX-Frame-Options: DENY\r\n\r\n",
        len = body.len(),
        reason = reason_phrase(status),
        ctype = content_type,
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        417 => "Expectation Failed",
        500 => "Internal Server Error",
        _ => "rscel",
    }
}

// ---------------------------------------------------------------- 路由

/// 路由与响应严格照 `assets/editor.html` 文件头注释里的契约。
fn route(req: &Request, session: &Session) -> Response {
    let path = if req.path == "/index.html" { "/" } else { req.path.as_str() };
    match (req.method.as_str(), path) {
        ("GET", "/") => Response {
            status: 200,
            content_type: "text/html; charset=utf-8".to_string(),
            body: EDITOR_HTML.as_bytes().to_vec(),
        },
        ("GET", "/api/initial") => Response::json(200, api::initial_json(session)),
        ("GET", "/api/source") => {
            let kind = form_get(&req.query, "kind").unwrap_or("rs");
            match api::artifact_text(session, kind) {
                Some(text) => Response {
                    status: 200,
                    // .rs / .map.json 都按纯文本给：前端是 `<pre>` + textContent。
                    // 声明成 application/json 反而会让别的工具试图解析它。
                    content_type: "text/plain; charset=utf-8".to_string(),
                    body: text.into_bytes(),
                },
                None => Response::json(
                    404,
                    Json::object(vec![field("error", Json::text("还没有构建产物：先 POST /api/build 再来读"))]),
                ),
            }
        }
        ("POST", "/api/check") => with_form(req, |pairs| {
            let source = require(pairs, "source")?;
            Ok(Response::json(200, api::check_json(source)))
        }),
        ("POST", "/api/graph") => with_form(req, |pairs| {
            let source = require(pairs, "source")?;
            Ok(Response::json(200, api::graph_json(source)))
        }),
        ("POST", "/api/trace") => with_form(req, |pairs| {
            let source = require(pairs, "source")?;
            let max_items = opt_usize(pairs, "maxItems")?;
            // `args` 缺省 = 终端不带 `--arg`：入口键全 `(unbound)`，一条说明都不少。
            let args = form_get(pairs, "args").unwrap_or("");
            Ok(Response::json(200, api::trace_json(source, max_items, args)))
        }),
        ("POST", "/api/build") => with_form(req, |pairs| {
            let source = require(pairs, "source")?;
            let mode = match form_get(pairs, "mode") {
                None | Some("release") => BuildMode::Release,
                Some("debug") => BuildMode::Debug,
                Some(other) => return Err(format!("未知 mode `{other}`；可用值 release|debug")),
            };
            Ok(Response::json(200, api::build_json(source, mode, session)))
        }),
        ("POST", "/api/save") => with_form(req, |pairs| {
            let source = require(pairs, "source")?;
            let file = form_get(pairs, "file").unwrap_or("");
            Ok(match api::save_json(source, file, session) {
                Ok(v) => Response::json(200, v),
                Err(msg) => Response::error(msg),
            })
        }),
        // 已知 API 路径但方法不对：405 比 404 诚实（路径确实是我们的）。
        (_, p) if p.starts_with("/api/") => Response::json(
            405,
            Json::object(vec![
                field("error", Json::text(&format!("`{p}` 不接受 {} 方法", req.method))),
                field("path", Json::text(p)),
            ]),
        ),
        _ => Response::json(
            404,
            Json::object(vec![
                field("error", Json::text("not found")),
                field("path", Json::text(&req.path)),
                field(
                    "hint",
                    Json::text(
                        "可用: GET / · GET /api/initial · GET /api/source?kind=rs|map|stdout · POST /api/check|graph|trace|build|save",
                    ),
                ),
            ]),
        ),
    }
}

/// 把「解 body 表单 → 跑 handler → 失败出 400」这条固定流程收在一个地方。
fn with_form<F>(req: &Request, f: F) -> Response
where
    F: FnOnce(&[(String, String)]) -> Result<Response, String>,
{
    let text = match std::str::from_utf8(&req.body) {
        Ok(t) => t,
        Err(e) => return Response::error(format!("请求体不是合法 UTF-8: {e}")),
    };
    let pairs = match form_decode(text) {
        Ok(p) => p,
        Err(e) => return Response::error(format!("表单解码失败: {e}")),
    };
    match f(&pairs) {
        Ok(r) => r,
        Err(msg) => Response::error(msg),
    }
}

fn require<'a>(pairs: &'a [(String, String)], key: &str) -> Result<&'a str, String> {
    form_get(pairs, key).ok_or_else(|| format!("表单缺少字段 `{key}`"))
}

/// 可选的整数上限字段；缺省或空串 → 用 api 的默认值，给了但非数字 → 400。
fn opt_usize(pairs: &[(String, String)], key: &str) -> Result<usize, String> {
    match form_get(pairs, key) {
        None => Ok(api::DEFAULT_MAX_ITEMS),
        Some(raw) => {
            let t = raw.trim();
            if t.is_empty() {
                return Ok(api::DEFAULT_MAX_ITEMS);
            }
            let n: usize = t.parse().map_err(|_| format!("`{key}` 需要非负整数，收到 {raw:?}"))?;
            // 夹到 1：`maxItems=0` 会让「至少走 1 轮」的兜底变成什么都不做（静默降级）。
            Ok(n.max(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(host: Option<&str>, origin: Option<&str>) -> Request {
        Request {
            method: "POST".to_string(),
            path: "/api/save".to_string(),
            query: Vec::new(),
            body: Vec::new(),
            host: host.map(str::to_string),
            origin: origin.map(str::to_string),
        }
    }

    #[test]
    fn authority_splits_port_only_when_that_is_what_it_is() {
        assert_eq!(host_of_authority("127.0.0.1:8421"), "127.0.0.1");
        assert_eq!(host_of_authority("evil.example:8421"), "evil.example");
        assert_eq!(host_of_authority("[::1]:8421"), "[::1]");
        assert_eq!(host_of_authority("127.0.0.1"), "127.0.0.1");
        // 裸 IPv6 的冒号不是端口分隔符（整串留给白名单去认 `::1`）。
        assert_eq!(host_of_authority("::1"), "::1");
        // 端口位不是数字 → 不剥，于是整串必然落在白名单外。
        assert_eq!(host_of_authority("127.0.0.1:abc"), "127.0.0.1:abc");
    }

    #[test]
    fn loopback_matching_is_exact_not_prefix_based() {
        for ok in ["127.0.0.1", "127.0.0.42", "127.255.255.254", "LOCALHOST", "[::1]", "::1"] {
            assert!(is_loopback_host(host_of_authority(ok)), "{ok} 应当算回环");
        }
        for bad in [
            "0.0.0.0",
            "192.168.1.5",
            "127.0.0.1.evil.example",
            "localhost.evil.example",
            "evil-localhost",
            "notlocalhost",
            "127.0.0.999",
            "127.0.0",
            "::2",
            "",
        ] {
            assert!(!is_loopback_host(host_of_authority(bad)), "{bad} 必须被拒（前缀/包含匹配会放行它）");
        }
    }

    #[test]
    fn origin_yields_its_authority_host_and_rejects_a_path_trick() {
        assert_eq!(origin_host("http://127.0.0.1:8421"), Some("127.0.0.1"));
        assert_eq!(origin_host("http://evil.example/127.0.0.1"), Some("evil.example"));
        assert_eq!(origin_host("https://localhost"), Some("localhost"));
        // `null`（file:// 与沙箱 iframe）没有 scheme → None → 由 guard_local 拒掉。
        assert_eq!(origin_host("null"), None);
        assert_eq!(origin_host(""), None);
    }

    /// `Expect` 的期望名解析：417 的判据全靠这一支，所以语法逐格钉住
    /// （逗号列表 / `;参数` / 多个头 / 空段 / 大小写与空白）。TCP 那一层另有
    /// `editor_test` 的四条真发请求的用例。
    #[test]
    fn expectation_names_follow_rfc_9110_comma_list_and_semicolon_parms() {
        let headers = |vals: &[&str]| -> Vec<(String, String)> {
            vals.iter().map(|v| ("expect".to_string(), (*v).to_string())).collect()
        };
        // 唯一被实现的那个期望（大小写与首尾空白都不该把它判成未知）。
        assert_eq!(expectation_names(&headers(&["100-continue"])), vec!["100-continue"]);
        assert_eq!(expectation_names(&headers(&[" 100-Continue "])), vec!["100-continue"]);
        // 逗号列表：每一项都是独立的期望，顺序与个数都保留 —— `["100-continue","999-never"]`
        // 这一格是「掺了一个未知令牌」，判据是**整串里每一个都必须被支持**，不是「有没有 100」。
        assert_eq!(
            expectation_names(&headers(&["100-continue, 999-never"])),
            vec!["100-continue", "999-never"]
        );
        // 多个 `Expect` 头等价于逗号拼接（RFC 9110 §7.2）：只读第一行会漏判第二个。
        assert_eq!(
            expectation_names(&headers(&["100-continue", "999-never"])),
            vec!["100-continue", "999-never"]
        );
        // 扩展的 `;参数` 不属于期望名，所以切在第一个 `;` 之前。
        assert_eq!(expectation_names(&headers(&["999-never; x=1"])), vec!["999-never"]);
        // 白名单常量本身就是判据：改它 = 改契约，这条会跟着动。
        assert_eq!(expectation_names(&headers(&[SUPPORTED_EXPECTATION])), vec!["100-continue".to_string()]);
        // 空段不产生期望：没有期望就没什么可失败的。
        assert!(expectation_names(&headers(&[""])).is_empty());
        assert!(expectation_names(&headers(&[" ", ",", "100-continue,"])).iter().any(|n| n == "100-continue"));
        assert!(expectation_names(&headers(&[", ,"])).is_empty());
        // 没有 `Expect` 头（浏览器的形状）= 空列表。
        assert!(expectation_names(&[("host".to_string(), "127.0.0.1".to_string())]).is_empty());
    }

    #[test]
    fn guard_local_accepts_loopback_shapes_and_refuses_the_rest() {
        // 本机客户端（curl / 同源页面）：有 Host、可以没有 Origin。
        assert!(guard_local(&req(Some("127.0.0.1:8421"), None)).is_ok());
        assert!(guard_local(&req(Some("localhost:8421"), Some("http://localhost:8421"))).is_ok());
        // 缺 Host = 无法确认来源 → 拒。
        assert!(guard_local(&req(None, None)).is_err(), "缺 Host 必须拒");
        // DNS rebinding 的形状。
        let err = guard_local(&req(Some("evil.example:8421"), None)).unwrap_err();
        assert!(err.contains("Host"), "消息要点名 Host：{err}");
        // 跨站页面（含 Origin: null）。
        for origin in ["http://evil.example", "https://127.0.0.1.attacker.example", "null"] {
            let err = guard_local(&req(Some("127.0.0.1:8421"), Some(origin))).unwrap_err();
            assert!(err.contains("Origin"), "消息要点名 Origin：{err}");
        }
    }

    /// P1-9 (b) 的判据正反两格：不存在的目录与「指着的是一个文件」都要给出理由，真目录放行。
    /// 反例必须单独钉：否则把判据写成「一律拒」也能让下面那条退 3 的用例绿。
    #[test]
    fn workdir_guard_rejects_missing_directories_but_lets_a_real_one_through() {
        let missing = std::env::temp_dir().join(format!("rscel-edit-missing-workdir-{}", std::process::id()));
        assert!(!missing.exists(), "夹具要的就是「这一格不存在」");
        let why = workdir_problem(&missing).expect("不存在的目录必须给出理由");
        assert!(why.contains("--workdir") && why.contains("已存在的目录"), "理由要点名 flag 与口径：{why}");
        assert!(workdir_problem(&std::env::temp_dir()).is_none(), "已存在的目录放行");

        // 指到一个**文件**上同样是启动错误：写根要能 join 出兄弟文件并 canonicalize 成目录。
        let a_file = std::env::temp_dir().join(format!("rscel-edit-workdir-is-a-file-{}.txt", std::process::id()));
        std::fs::write(&a_file, b"x").unwrap();
        assert!(workdir_problem(&a_file).is_some(), "文件不是目录");
        let _ = std::fs::remove_file(&a_file);

        // P1-17：这句是给用户在终端里抄的那一行 ⇒ 走 [`api::path_text`] 那一套口径。
        // 夹具刻意用 `/` 形状（`rscel edit D:/proj/doc --workdir D:/proj/doc` 是实测到的敲法）。
        let missing_slashed = std::env::temp_dir().join(format!("rscel-edit-missing-workdir-3-{}", std::process::id()));
        let typed = missing_slashed.to_string_lossy().replace('\\', "/");
        let why = workdir_problem(Path::new(&typed)).expect("`/` 形状的同一个不存在目录也要给出理由");
        assert!(!why.contains(r"\\?\"), "启动错误里不许出现 verbatim 前缀：{why}");
        // 混分隔符的判据只看**被回显的那串路径**：消息正文里本来就有一个 `/api/save`。
        let echoed = why.trim_start_matches("--workdir `").split('`').next().unwrap_or("");
        assert_eq!(echoed, api::path_text(&missing_slashed), "回显的写根必须出自同一个口径：{why}");
        if cfg!(windows) {
            assert!(echoed.contains('\\') && !echoed.contains('/'), "Windows 上回显只该有一套分隔符：{echoed}");
        }
    }

    /// P1-17 点名的另一格：启动横幅。条目原话是「横幅与『已保存到 …』要么两处一起统一，
    /// 要么都不动」，所以这一条与 `api::tests` 里那两条成对 —— 只改 save 那一路会让用户
    /// 在**同一次启动的输出**里看到 `D:/…/doc` 与 `D:\…\doc\new.rscel` 两套形状（比改前更糟）。
    #[test]
    fn the_startup_banner_prints_the_same_path_shape_as_the_save_receipt() {
        let dir = std::env::temp_dir().join(format!("rscel-edit-banner-p117-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, "entry main;\ncell main;\nreceive();\nexit go with();\n").unwrap();
        let typed = doc.to_string_lossy().replace('\\', "/");
        let session = Session::new(Some(PathBuf::from(&typed)), None).expect("夹具会话要真建起来");

        let banner = edit_banner(&session);
        // 期望串在这里**自己算**（不走 `api::path_text`）：否则把那两步改写撤成恒等时，
        // 这一条会跟着一起变成"与实现同义反复"而照样绿 —— 2026-10-18 的撤除打靶就是这么
        // 抓到本条第一版是假闸门的（temp 目录本来就是反斜杠，`/` 形状压根没被判到）。
        let doc_back = doc.to_string_lossy().replace('/', "\\");
        let wdir_back = session.workdir.to_string_lossy().replace('/', "\\");
        assert!(!banner.contains(r"\\?\"), "横幅里不许出现 verbatim 前缀：{banner}");
        assert!(
            banner.contains(&doc_back) && banner.contains(&wdir_back),
            "两行路径都得是反斜杠那一套（POSIX 上这两个 replace 是恒等，所以两平台同判）：{banner}"
        );
        assert!(banner.contains("可写范围") && banner.contains("文档:"), "横幅的字段一个没少：{banner}");
        if cfg!(windows) {
            assert!(
                banner.contains('\\') && !banner.contains(&typed) && !banner.contains('/'),
                "Windows 上不许把用户敲的 `/` 形状原样印回横幅（那是改前那一格），实测：{banner}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 启动检查真的接在 `run_edit` 上，而且排在起服务**之前**。
    /// 为什么这条要自己起线程 + 5 s 兜底：撤掉那一支以后 `run_edit` 不是「返回错的码」，
    /// 而是**真的把服务起起来然后永久 block**（`server.block()`），直接调它就把整个
    /// `cargo test` 挂死了（本仓库环境坑里记过一条「没有超时兜底的测试会永远等下去」）。
    /// 判据因此写成「必须在预算内返回 3」：摘掉检查 ⇒ 这条红在「没回来」，不拖垮门禁。
    /// 为什么不在 `cli::parse` 里判：那里是纯函数，不碰文件系统（`cli.rs` 模块头的规矩）。
    #[test]
    fn run_edit_refuses_an_unusable_workdir_with_exit_code_3_and_never_binds() {
        let missing = std::env::temp_dir().join(format!("rscel-edit-missing-workdir-2-{}", std::process::id()));
        assert!(!missing.exists(), "夹具要的就是「这一格不存在」");
        let handle = thread::spawn(move || run_edit(&EditOptions { file: None, port: 0, workdir: Some(missing) }));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !handle.is_finished() {
            if std::time::Instant::now() >= deadline {
                panic!("run_edit 没在 5 s 内返回 ⇒ 写根检查不在起服务之前，服务真起来了（这一格判红，别等它）");
            }
            thread::sleep(Duration::from_millis(20));
        }
        match handle.join() {
            Ok(code) => assert_eq!(code, 3, "写根不可用按 §4.1 的 IO/参数档退 3，而不是带着它等用户点保存"),
            Err(_) => panic!("run_edit 不该 panic"),
        }
    }
}
