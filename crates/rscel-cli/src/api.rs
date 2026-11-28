//! `rscel edit` 的端点载荷（HTTP 传输在 [`crate::serve`]，这里只管「数据形状」）。
//!
//! ## 字段名的来源
//!
//! **全部照抄 `assets/editor.html` 文件头注释里的契约**，一个字段都不自创：
//! 前端已经写好且是唯一消费者，改名等于两边同时改一遍还得不到任何收益。
//! 返回里多带的几个字段（`reachable`、`returns`、`col`、`parent`、`synced`）
//! 是 topology 模型里已有的数据 —— 多给不破坏前端，少给会让 §16.4 要求的
//! 「标注 group / 并发上限 / 键名 / go with vs read with / 风险点」显示不出来。
//!
//! ## 行列一律是 DSL 行列
//!
//! `/api/check` 的 `line`/`col` 取自 `Diagnostic.span`（parser 的源位置），
//! **不是**生成 Rust 的行号。rustc 的报错只出现在 `/api/build` 的 `mapped` 里，
//! 且已被 §15.2 的 errmap 反映射回 DSL 位置 —— 把生成文件的行号给前端，
//! 点过去是一坨用户既看不到也不该改的代码，那正是 §15.2 要消灭的体验。
//!
//! ## 依赖方向
//!
//! 只用 `rscel_parser` / `rscel_check` / `rscel_gen` 的公开接口；
//! `serve → api` 单向（api 不认识 HTTP，才能被 `rscel graph/trace` 复用）。

use crate::errmap;
use crate::json::{field, Json};
use crate::{run_build_with, BuildMode};
use rscel_check::topology::Node;
use rscel_check::{topology, trace};
use rscel_parser::{parse_program, Diagnostic, Program, RawBlockPart, Severity, Stmt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

/// 没带文件启动时的内置样例（服务端给 `/api/initial`；页面离线打开另有自己的一份）。
pub const BUILTIN_SAMPLE: &str = r#"entry main;

// 附录 A.1：jump loop 版阶乘。`rscel edit` 没带文件时的内置样例。
cell main;
receive();
let five: i64 = 5;
jump fact go with(five -> n, 1i64 -> acc);

cell fact;
receive(n: i64, acc: i64) as (cur, sum);
let next = cur - 1;
let next_acc = sum * cur;
jump loop fact when next > 0 go with(next, next_acc);
out(next_acc);
exit go with(next_acc -> result);
"#;

/// 一次 `rscel edit` 会话：启动时确定的部分只读，构建产物用 Mutex 保护。
#[derive(Debug)]
pub struct Session {
    /// 命令行指定的 `.rscel` 文件（`/api/save` 白名单目标之一）。
    pub file: Option<PathBuf>,
    /// 初始文档正文。
    pub source: String,
    /// `/api/save` 的允许根目录（不带 `--workdir` 时 = 文档的父目录，见 [`default_workdir`]）。
    pub workdir: PathBuf,
    /// 产物临时目录 `temp_dir()/rscel-edit-<pid>`：**不污染用户源文件目录**。
    pub artifact_dir: PathBuf,
    /// 本次会话的产物名前缀。目录按约定用 pid 命名，但同一进程里可能有多个
    /// Session（集成测试就是），所以文件名要再带一层唯一后缀，
    /// 否则两个会话的 `edit-1.rscel` 会互相覆盖，构建结果随机串台。
    pub build_prefix: String,
    /// 第几次 build，只用于**退路名** `{prefix}-{n}`（探针判稳定名写不进去时才用得上）。
    ///
    /// 它原本还兼着一层含义："每次 build 递增，让并发构建不互相覆盖中间产物"。
    /// P2-③a 把名字固定成 `{prefix}-last` 之后那一层保护就只剩探针说"写不进去"时才生效了，
    /// 于是同一会话的两次并发构建会共用同一套 `.rscel`/`.rs`/`.exe` —— 由
    /// [`Session::build_slot`] 串行掉，不再靠名字错开（docs/05 P2-⑩）。
    pub builds: AtomicUsize,
    /// 上一次 build 的产物，供 `GET /api/source?kind=rs|map|stdout` 读文本。
    pub artifacts: Mutex<Artifacts>,
    /// **按会话**的构建串行锁（docs/05 P2-⑩，维护者 2026-10-13 裁定取 (c)）。
    ///
    /// 私有的理由是这条不变量只能靠"没有别处能拿到它"来保证：所有构建都必须走
    /// [`build_json`] 且只走一次锁。
    build_serial: Mutex<()>,
    /// 本会话**上一次由白名单落成的目标**，存的是 canonical 之后的绝对路径。
    ///
    /// 为什么需要它（`docs/05` P1-34，原登记号 P1-30）：`/api/save` 的回执 `file` 会被前端
    /// 存进 `state.file` 并在下一次保存时**原样 POST 回来**，而绝对路径那一支的白名单原来
    /// 只认"启动时那个文件" ⇒ 只要第一次保存写的是文档旁边的新文件，第二次保存必被 400，
    /// 页面上只是状态栏换一行红字。
    ///
    /// 为什么这一条**不放宽**写面：能进这里的值只有一个来源 —— [`save_target`] 自己返回的
    /// 那两种目标（启动文件、或写根直接下面那个 `.rscel`）。新放行的每一个绝对路径都是
    /// 白名单刚刚允许写过的那一个文件本身，§15.10 上面那行「写根」判据一字未改。
    ///
    /// 为什么是**一格**而不是一个集合：页面同时只持有一个 `state.file`（它只由 `/api/initial`
    /// 与保存回执两处赋值），"最近一次落成的目标"就覆盖了真实流程；记成集合等于把写面从
    /// "这一页正在编辑的那个文件"扩成"这一页历史上碰过的所有文件"，而后者没有需求在推。
    ///
    /// 代价写明：这是**会话内存态**，重启 `rscel edit` 即失效 —— 与 P1-9 那句"写根跟着文档走"
    /// 同样只在会话内成立。
    last_saved: Mutex<Option<PathBuf>>,
}

/// 上一次构建的可见产物。
#[derive(Debug, Default, Clone)]
pub struct Artifacts {
    pub rs: Option<String>,
    pub map: Option<String>,
    pub stdout: String,
    pub stderr: String,
    pub exit: i32,
    pub built: bool,
}

impl Session {
    /// 新建会话。`workdir = None` 时的写根见 [`default_workdir`]（带文件 ⇒ 文档的父目录，
    /// 不带 ⇒ 进程当前工作目录）；测试注入临时目录，这样「允许写」与「拒绝越界」两条分支都能真跑到。
    pub fn new(file: Option<PathBuf>, workdir: Option<PathBuf>) -> std::io::Result<Session> {
        let workdir = match workdir {
            Some(w) => w,
            None => default_workdir(file.as_deref())?,
        };
        let (source, given) = match &file {
            Some(p) => (std::fs::read_to_string(p)?, Some(p.clone())),
            None => (BUILTIN_SAMPLE.to_string(), None),
        };
        let artifact_dir = std::env::temp_dir().join(format!("rscel-edit-{}", std::process::id()));
        std::fs::create_dir_all(&artifact_dir)?;
        // 会话名后缀取当前时刻的纳秒：够用且零依赖（不需要随机数 crate）。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let build_prefix = format!("edit-{}-{}", std::process::id(), nanos);
        Ok(Session {
            file: given,
            source,
            workdir,
            artifact_dir,
            build_prefix,
            builds: AtomicUsize::new(0),
            artifacts: Mutex::new(Artifacts::default()),
            build_serial: Mutex::new(()),
            last_saved: Mutex::new(None),
        })
    }

    /// 锁产物表。**中毒的锁必须继续用**：某条连接的线程 panic 时若直接 unwrap，
    /// 之后每个 `/api/build` 都会跟着崩；而 panic 本来只该崩那一条连接。
    pub fn artifacts(&self) -> MutexGuard<'_, Artifacts> {
        self.artifacts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 取本次构建的**会话串行权**，一直握到 `build_json` 返回。
    ///
    /// ## 为什么非要有这把锁
    ///
    /// `serve.rs` 每连接一条线程，所以同一会话的两个 `/api/build` 是**并发**跑的；
    /// 而 P2-③a 之后它们选中同一个产物名，共用同一套中间文件。`build_json` 的第一段是
    /// 「写 `{stem}.rscel` → 把它**读回来**再 parse」，于是后写入的那一份会被先构建的那一份
    /// 读进去 —— 用户点了一次 build，拿回来的是**另一个程序**的运行结果，而且两边都退 0。
    /// 2026-10-12 的实测是 10/32 个线程串内容；本批把台子固化成
    /// `crates/rscel-cli/tests/build_serial_test.rs`，没加这把锁时**4 次跑 4 次红**
    /// （分别红在第 1、1、1、2 轮），还抓到另一种更隐蔽的形状：`exit=0` 但
    /// `stdout` 为空、返回的 `exePath` 指向一个不存在的文件（见 docs/05 P2-⑩）。
    ///
    /// ## 为什么是「串行」而不是「每次构建一个独占名字」
    ///
    /// §16.2 的缓存键按定义锁死**整次 rustc 调用**，`.rs` 路径与 `-o` 目标名都在键里
    /// （`build_cache.rs:135` 的第一帧就是 `rs_path`）⇒ 换独占名等于**每次必 miss**，
    /// 也就等于放弃 P2-③a 实测到的 3.85x–4.02x。串行是三条候选里唯一同时保住
    /// 稳定名与缓存的那一条，代价是同会话连点第二次要排队（约一次构建的长度）。
    ///
    /// ## 粒度
    ///
    /// 锁在 `Session` 上而不是进程全局：不同会话的产物名带各自的 `build_prefix`，
    /// 本来就不共用文件，全进程串行只会让多开的编辑器互相排队（裁定明写"按会话而不是全进程"）。
    ///
    /// ## 锁序
    ///
    /// 只允许 `build_slot` → [`artifacts`](Session::artifacts) 这一个方向。
    /// 反向路径不存在：`artifacts()` 的三处调用都在 `build_json` 内部或只做纯读
    /// （[`artifact_text`]），没有任何地方持着产物锁去起构建。
    ///
    /// 中毒之后继续用，理由与 [`artifacts`](Session::artifacts) 相同：某条连接的线程
    /// panic 只该崩那一条连接，不该让后续构建全跟着崩。
    pub fn build_slot(&self) -> MutexGuard<'_, ()> {
        self.build_serial.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 取「上一次落成的目标」那格。
    ///
    /// 锁序上它是**独立的一把**：只在 [`save_target`] 读、[`save_json`] 写，两处都不持别的锁，
    /// 所以既不会与 `build_slot` → `artifacts` 那条链拼成环，也不许在持着它的时候去拿别的锁。
    /// 中毒之后继续用，理由与 [`artifacts`](Session::artifacts) 相同。
    pub fn last_saved(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.last_saved.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `rscel edit` 没带 `--workdir` 时的写根（`docs/05` P1-9，维护者 2026-10-13 裁定取 (a)）。
///
/// 为什么是**文档的父目录**而不是进程 cwd：`/api/save` 起新文件是「给这份文档另存一个」，
/// 落在进程 cwd 等于掉进一个与文档毫无关系的目录 —— 2026-10-11 登记的实测形状是
/// `edit target/scratch/doc/named.rscel` 却把 `brand_new.rscel` 写到仓库根，而不是文档旁边。
///
/// 裸文件名（`edit x.rscel`）的父目录在 `Path` 上是**空串**，此时文档本身就在 cwd 里，
/// 两种口径重合 ⇒ 空串退回 cwd 不是特例，是同一条规则的边界。
/// 绝对路径与带目录的相对路径都取字面父目录，**不 canonicalize**：
/// `save_target` 两头都会 canonicalize 之后再比，而横幅那一行是**用户自己写的根**，
/// canonicalize 会把 junction/symlink 换成解析后的真位置，用户照着那行去放文件反而对不上。
/// （旧注释给的另一个理由 —— Windows 上 canonicalize 带出的 `\\?\` 前缀会印进横幅 ——
/// 现在由 [`path_text`] 兜住，`docs/05` P1-17；"不 canonicalize"这条本身不动。）
fn default_workdir(file: Option<&Path>) -> std::io::Result<PathBuf> {
    match file.and_then(|p| p.parent()).filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => Ok(parent.to_path_buf()),
        None => std::env::current_dir(),
    }
}

/// 把**我们自己算出来的**路径转成给用户抄的那串字（`docs/05` P1-17，批次裁定取 (b)）。
///
/// 只做两件事，都不改判据：
/// 1. 剥掉 Windows 的 verbatim 前缀 —— `std::fs::canonicalize` 出来的一定带 `\\?\`
///    （`\\?\UNC\server\share` 剥回 `\\server\share`），而那一串既抄不进资源管理器、
///    也粘不回命令行；`\\.\` 那种设备名不是 canonicalize 会产出的形状，原样留着；
/// 2. Windows 上把 `/` 统一成 `\` —— 写根取自命令行里那份**字面**父目录
///    （[`default_workdir`] 刻意不 canonicalize，为的就是横幅能读），用户传
///    `edit D:/proj/doc/base.rscel` 时 `Path::join` 会在末尾接出 `doc\brand_new.rscel`，
///    同一条消息里两种分隔符混着印。
///
/// 为什么剥前缀**不弱化**白名单：安全边界靠的是 `save_target` 里拿 canonical 值做**比较**，
/// 与这里打印哪个无关；剥掉前缀之后剩下的仍是判据实际比过的那个数（symlink/junction 已解析）。
/// 反过来若改印「用户以为的根」（候选 (a)），文案会在 junction 场景说谎。
///
/// 非 Windows 上两步都不做：POSIX 里 `/` 是唯一分隔符（换掉会造出一个不存在的路径），
/// 而 `\\?\` 是一个**合法文件名**。
///
/// 口径边界：只有**我们在报一个真位置**的那一格走这里 —— 启动横幅、`--workdir` 那句启动错误、
/// `/api/save` 的 `已保存到`/`file`、三条拒绝文案、`/api/build` 的三串产物路径。
/// 启动参数本身（文档路径、写根）也算"在报位置"，因为它们与消息里的其它路径要拼成同一套形状。
/// 唯一不走的是**把用户 POST 上来的那一串原样回显**的格（如「`{file}` 后缀不符」里的 `{file}`）——
/// 那句的判据是"你说的就是这几个字"，改一个字都可能让用户对不上自己发的请求。
pub fn path_text(p: &Path) -> String {
    let raw = p.to_string_lossy().into_owned();
    // 用 `cfg!` 而不是 `#[cfg]` 分两支：两步改写都留在**同一份编译单元**里，
    // 非 Windows 上这条只是常量折叠成"原样返回"，而被调的那两个纯函数不会因为
    // dead_code 消失 ⇒ 单测在任何一台机器上都能判"前缀怎么剥、分隔符怎么统一"。
    if cfg!(windows) {
        unify_windows_separators(&strip_verbatim(&raw))
    } else {
        raw
    }
}

/// 第一步：剥 Windows 的 verbatim 前缀（纯字符串，跨平台可测）。
fn strip_verbatim(s: &str) -> String {
    const UNC: &str = "\\\\?\\UNC\\";
    const LITERAL: &str = "\\\\?\\";
    if let Some(rest) = s.strip_prefix(UNC) {
        return format!("\\\\{rest}");
    }
    if let Some(rest) = s.strip_prefix(LITERAL) {
        return rest.to_string();
    }
    s.to_string()
}

/// 第二步：把 `/` 统一成 `\`（只在 Windows 分支里被 [`path_text`] 调用）。
fn unify_windows_separators(s: &str) -> String {
    s.replace('/', "\\")
}

// ---------------------------------------------------------------- 端点

/// `GET /api/initial` → `{file, source}`
pub fn initial_json(session: &Session) -> Json {
    Json::object(vec![
        field("file", Json::opt(session.file.as_ref().map(|p| Json::text(&initial_file_text(p))))),
        field("source", Json::text(&session.source)),
    ])
}

/// 交回给前端「这份文档落在哪」的那串字（`/api/initial` 的 `file`，`docs/05` P1-34）。
///
/// 为什么这里要先 canonical 再 [`path_text`]：这一串会被页面存进 `state.file`（`editor.html`
/// 的 `boot()`）、保存时**原样 POST 回来**，而 `save_target` 的绝对路径那一支只认两格。
/// 相对带目录启动（`rscel edit target/…/doc/base.rscel`，2026-10-18 在机器上残留的 stress
/// 服务命令行里实测到这就是有人真用的形状）时，命令行那串字本身就是相对的，原样交回会被
/// 当成「相对写根的名字」再拼一遍写根 ⇒ **第一次**保存就 400，理由里那串目录套了两层。
/// 交回绝对形状才与 [`save_json`] 的回执同构 —— 回执的形状必须就是入口的形状。
///
/// canonical 失败时退回原样而不是报错：`file` 是**回显**不是判据，判据在 `save_target` 里
/// 自己再算一次；把一份读得进来、只是暂时不在原位的文档弄成 500，等于让用户失去编辑器。
fn initial_file_text(p: &Path) -> String {
    match canonical(p) {
        Ok(c) => path_text(&c),
        Err(_) => path_text(p),
    }
}

/// `POST /api/check` → `{diagnostics:[{code,severity,message,detail,cell,line,col}], cells, errors, warnings}`
pub fn check_json(source: &str) -> Json {
    let parsed = parse_program(source, 0);
    // parse 有错时契约表是基于残缺 AST 建的，再叠一层 E042/E044 是二阶噪声；
    // 与 `rscel check` 的既有行为一致：先只交语法错误。那一支因此**不跑** check ——
    // 改前是白跑一趟再把结果丢掉，而 `check_all` 还多带一次 D2 求解（`docs/05` P1-28）。
    let diagnostics: Vec<Diagnostic> = if parsed.has_errors() {
        parsed.diagnostics.clone()
    } else {
        crate::check_all(&parsed.program).diagnostics
    };
    let errors = diagnostics.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diagnostics.iter().filter(|d| d.severity == Severity::Warning).count();
    Json::object(vec![
        field("diagnostics", Json::Arr(diagnostics.iter().map(diag_json).collect())),
        field("cells", Json::Int(parsed.program.cells().count() as i64)),
        field("errors", Json::Int(errors as i64)),
        field("warnings", Json::Int(warnings as i64)),
    ])
}

fn diag_json(d: &Diagnostic) -> Json {
    Json::object(vec![
        // code 给**数字**：前端自己 `RSC-${severity}${String(code).padStart(3,"0")}`，
        // 而 severity 单独一个字段（W 级诊断不能靠码值猜前缀 —— 字母必须由这个字段决定，
        // 2026-10-12 之前前端两处模板把它写死成 `E`，docs/05 P2-⑥）。
        field("code", Json::Int(d.code as i64)),
        field("severity", Json::text(match d.severity { Severity::Error => "error", Severity::Warning => "warning" })),
        field("message", Json::text(&d.message)),
        field("detail", Json::opt_str(&d.detail)),
        field("cell", Json::opt_str(&d.cell)),
        field("line", Json::Int(d.span.line as i64)),
        field("col", Json::Int(d.span.col as i64)),
    ])
}

/// `POST /api/graph` → `{entry, nodes, edges, groups}`
pub fn graph_json(source: &str) -> Json {
    let parsed = parse_program(source, 0);
    graph_of(&parsed.program)
}

/// 拓扑模型 → 前端字段（`rscel edit` 与将来的其它消费者共用）。
pub fn graph_of(program: &Program) -> Json {
    let topo = topology::topology_of(program);
    Json::object(vec![
        field("entry", Json::opt_str(&topo.entry)),
        field("nodes", Json::Arr(topo.nodes.iter().map(|n| node_json(program, n)).collect())),
        field("edges", Json::Arr(topo.edges.iter().map(edge_json).collect())),
        field("groups", Json::Arr(topo.groups.iter().map(group_json).collect())),
    ])
}

fn node_json(program: &Program, n: &Node) -> Json {
    Json::object(vec![
        field("name", Json::text(&n.name)),
        field("line", Json::Int(n.line as i64)),
        field("col", Json::Int(n.col as i64)),
        // 契约头里的 `cols`：解释成「入口槽位数」（前端布局真正用的是 receive 数组，
        // 这里补一个同义字段只为让 curl 出来的 JSON 自解释）。
        field("cols", Json::Int(n.receive.len() as i64)),
        field(
            "receive",
            Json::Arr(
                n.receive
                    .iter()
                    .map(|s| {
                        Json::object(vec![
                            field("key", Json::text(&s.key)),
                            field("pkg", Json::opt_str(&s.pkg)),
                            field("ty", Json::opt_str(&s.ty)),
                            field("alias", Json::text(&s.alias)),
                        ])
                    })
                    .collect(),
            ),
        ),
        field(
            "outputs",
            Json::Arr(
                n.outputs
                    .iter()
                    .map(|o| Json::object(vec![field("key", Json::text(&o.key)), field("expr", Json::text(&o.expr))]))
                    .collect(),
            ),
        ),
        field("is_entry", Json::Bool(n.is_entry)),
        field("needs_async", Json::Bool(needs_async(program, &n.name))),
        field("terminal", Json::text(&n.terminal)),
        field("reachable", Json::Bool(n.reachable)),
        field("risks", Json::strs(&n.risks)),
        field("stmts", Json::Int(n.stmts as i64)),
    ])
}

fn edge_json(e: &rscel_check::topology::Edge) -> Json {
    Json::object(vec![
        field("from", Json::text(&e.from)),
        field("to", Json::text(&e.to)),
        field("kind", Json::text(e.kind.as_str())),
        field("mode", Json::opt_str(&e.mode)),
        field("keys", Json::strs(&e.keys)),
        field("group", Json::opt_str(&e.group)),
        field("limit", Json::opt_str(&e.limit)),
        field("over", Json::opt_str(&e.over)),
        field("cond", Json::opt_str(&e.cond)),
        field("returns", Json::strs(&e.returns)),
        field("stmt", Json::Int(e.stmt as i64)),
        field("line", Json::Int(e.line as i64)),
        field("col", Json::Int(e.col as i64)),
        field("in_block", Json::Bool(e.in_block)),
    ])
}

fn group_json(g: &rscel_check::topology::Group) -> Json {
    Json::object(vec![
        field("name", Json::text(&g.name)),
        field("parent", Json::text(&g.parent)),
        field("targets", Json::strs(&g.targets)),
        field("limit", Json::opt_str(&g.limit)),
        field("over", Json::opt_str(&g.over)),
        field("slots", Json::Int(g.slots as i64)),
        field("synced", Json::Bool(g.synced)),
    ])
}

/// `POST /api/trace` → `{steps:[{seq,cell,stmt,line,kind,text,packet,group,note}], notes}`
///
/// `args` 是页面那根文本框的**原文**（空格或逗号分隔的 `--arg` 串），本函数只切串、
/// 不解释含义 —— 落位判据在 `rscel_check::trace` 里，与终端 `rscel trace --arg` 同一份。
pub fn trace_json(source: &str, max_items: usize, args: &str) -> Json {
    trace_of_json(&trace::trace_program(&parse_ok(source), &trace_opts(max_items, &entry_args_from_text(args))))
}

/// 前端 `maxItems` 只给了数字，其它上限用默认值（step 5000 / 深度 64）。
pub fn trace_opts(max_items: usize, entry_args: &[String]) -> trace::TraceOptions {
    trace::TraceOptions { max_items: max_items.max(1), entry_args: entry_args.to_vec(), ..Default::default() }
}

/// 把 `--arg` 串切成实参向量：按 ASCII 空白与逗号分隔，空段丢掉。
///
/// 为什么切串在编译器侧而不是页面里：页面只做一次 `URLSearchParams` 编码，实参的形状
/// 与落位判据（具名优先占槽、位置值填空槽）就全都只有一份实现，前端拿不到也改不动它。
/// 代价写进 `docs/02` §11.3 与 README：**含空格或逗号的值在页面上表达不出来**（会被切成两个
/// 实参），需要那种值时走终端的 `--arg`。
pub fn entry_args_from_text(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_ascii_whitespace() || c == ',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

fn parse_ok(source: &str) -> Program {
    parse_program(source, 0).program
}

/// 把 [`trace::Trace`] 序列化成前端字段。
pub fn trace_of_json(t: &trace::Trace) -> Json {
    Json::object(vec![
        field(
            "steps",
            Json::Arr(
                t.steps
                    .iter()
                    .map(|s| {
                        Json::object(vec![
                            field("seq", Json::Int(s.seq as i64)),
                            field("cell", Json::text(&s.cell)),
                            field("stmt", Json::Int(s.stmt as i64)),
                            field("line", Json::Int(s.line as i64)),
                            field("col", Json::Int(s.col as i64)),
                            field("kind", Json::text(s.kind.as_str())),
                            field("text", Json::text(&s.text)),
                            field(
                                "packet",
                                Json::Arr(
                                    s.packet
                                        .iter()
                                        .map(|p| {
                                            Json::object(vec![
                                                field("key", Json::text(&p.key)),
                                                field("value", Json::text(&p.value)),
                                                field("died", Json::Bool(p.died)),
                                            ])
                                        })
                                        .collect(),
                                ),
                            ),
                            field("group", Json::opt_str(&s.group)),
                            field("note", Json::opt_str(&s.note)),
                        ])
                    })
                    .collect(),
            ),
        ),
        field("notes", Json::strs(&t.notes)),
    ])
}

/// `/api/build` 的稳定产物名（`docs/05` P2-③a）。
///
/// **为什么这个名字值一整条缓存**：§16.2 的键按定义锁死**整次 rustc 调用**，而 `.rs` 的
/// 路径字符串与 `-o` 的目标名都会嵌进产物（PE 调试目录里的 `<name>.pdb`），所以产物名
/// 每变一次就必然 miss。原来的 `{build_prefix}-{n}` 让编辑器点一次 build 就是一个新键，
/// 「一键 build+run」这条终极目标 2 的主路径永远吃不到缓存。
const STABLE_STEM: &str = "last";

/// 选本次构建的产物名：稳定名能覆盖就用稳定名，否则退回递增名。
///
/// 返回的第二项是**要转告用户的那一行**（只在退用时是 `Some`）。退路必须留着：
/// 递增名原本绕开的是「运行中的 exe 不能被替换」，把名字固定死之后，如果上一次产物还在跑，
/// rustc 会直接失败。所以这里先探测再决定，而不是等 rustc 撞墙。
/// 探测失败的那一次读起来就是旧行为（递增名 + 必然重编），**不会**把一个写不进去的产物
/// 说成构建成功，也不会静默换名。
fn pick_stem(session: &Session, n: usize) -> (String, Option<String>) {
    let stable = format!("{}-{}", session.build_prefix, STABLE_STEM);
    let stable_exe = session.artifact_dir.join(format!("{}{}", stable, std::env::consts::EXE_SUFFIX));
    // 先探 exe 再探 pdb：正在运行的镜像会让 exe 打不开（共享冲突），而 pdb 通常不被占用；
    // 两个都探是因为只要有一个写不进去，rustc 那一次调用就会失败。
    let blocked = exe_replacement_blocked(&stable_exe)
        .or_else(|| exe_replacement_blocked(&stable_exe.with_extension("pdb")));
    match blocked {
        None => (stable, None),
        Some(why) => {
            let fresh = format!("{}-{}", session.build_prefix, n);
            (
                fresh.clone(),
                Some(format!(
                    "RSC: 稳定产物名 {} 写不进去（{why}），本次退回 {fresh}；\
                     增量缓存的键含产物名，所以退回的那一次会真的重编 rustc。\
                     下一次构建若产物已释放就会回到稳定名。",
                    path_text(&stable_exe)
                )),
            )
        }
    }
}

/// 「这个文件位置下次能不能被覆盖」：不存在 → 能；存在但**按 linker 那个方向**打不开 → 给出原因。
///
/// **判据为什么必须是"能不能以独占方式打开"，而不是"能不能以写方式打开"**
/// （`docs/05` P2-⑦ 那条里有 13 格实测表，以及这套台子是怎么搭的）：
/// `link.exe` 打开 `-o` 目标时 `dwShareMode = 0`，而 std 的 `OpenOptions` 默认交出
/// `READ|WRITE|DELETE` 三个共享位。Windows 的共享检查是**双向**的 —— 本次请求的访问要已被
/// 开句柄的 share 掩码放行，而**已开句柄请求的访问**也要被本次句柄的 share 掩码放行。
/// 旧判据只要求写访问、自己却交出全部共享位，于是在"另一个进程正以默认共享位读这个 exe"
/// 那一格说"能覆盖"，紧接着 linker 用 share=0 打开同一位置必然失败：
/// 实测那一格 `write=OK / exclusive=BLOCKED / rustc 退 2 + LNK1104`（占住 `.pdb` 的同形状是
/// `LNK1201`）。编辑器那条偶发红（上一次 run 刚用过稳定名产物）漏的就是这一格。
fn exe_replacement_blocked(path: &Path) -> Option<String> {
    if !path.exists() {
        return None;
    }
    match open_as_linker_would(path) {
        Ok(_) => None,
        Err(e) => Some(format!("{}, os error {:?}", e, e.kind())),
    }
}

/// 按 linker 的打开方式探一次：**要写访问 + 不交出任何共享位**。
///
/// 刻意不给 `create`，所以走 `OPEN_EXISTING`：判据本身不会把上一次那个还能跑的产物截成 0 字节
/// （实测过带 `truncate` 的形状，它会真的清空文件，退路那次就把旧产物毁了）。
#[cfg(windows)]
fn open_as_linker_would(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).share_mode(0).open(path)
}

/// POSIX 没有 Windows 的共享掩码语义（写一个正在执行的镜像本来就失败，`ETXTBSY`），
/// 所以非 Windows 侧维持"以写方式打开"这一判据 —— 它在那边已经是同一个问题。
#[cfg(not(windows))]
fn open_as_linker_would(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).open(path)
}

/// 在指定产物名下跑一次完整构建，输出文本追加进 `buf`，返回退出码。
///
/// 从 [`build_json`] 里抽出来只为一件事：P2-⑨ 需要在**同一个会话里连跑两次**
/// （稳定名一次、递增名一次），两次必须走逐字相同的那条流水线，否则"重试"其实是另一套代码。
fn build_at_stem(session: &Session, source: &str, mode: BuildMode, stem: &str, buf: &mut String) -> i32 {
    let src_path = session.artifact_dir.join(format!("{stem}.rscel"));
    let exe_path = session.artifact_dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
    match std::fs::write(&src_path, source) {
        Err(e) => {
            buf.push_str(&format!("RSC: cannot write {}: {e}\n", path_text(&src_path)));
            3
        }
        Ok(()) => run_build_with(&src_path, &exe_path, mode, &mut |line| {
            buf.push_str(line);
            buf.push('\n');
        }),
    }
}

/// 该不该换递增名重试，以及 rustc 报的是哪个链接错误号。三条合取，缺一不可：
/// ① 这次用的是**稳定名**（探针说过"能覆盖"）。已经走过退路的那一次不再重试 ——
///    递增名每个构建号只有一个，退了再退就没有名字可退。
/// ② rustc 退出码 2（编译失败）。退 3 是我们这边的 IO/参数失败，换名解决不了。
/// ③ 输出里真有 [`errmap::linker_could_not_open_target`] 认得的那一行。
fn linker_retry_code(used_stable_name: bool, exit: i32, sink_text: &str) -> Option<&'static str> {
    if !used_stable_name || exit != 2 {
        return None;
    }
    errmap::linker_could_not_open_target(sink_text)
}

/// 换名重试那一行要转告用户的话。
///
/// **为什么必须点名稳定名那条路径**：rustc 那句汇总行里没有文件名（`code` 为 null、无 span，
/// `docs/05` P2-⑨ 记的实测约束①），所以"是哪个位置被占住"只能来自"这是我们自己传给 `-o`
/// 的那个路径"这一条事实，不能靠解析 rustc 的消息。
fn linker_retry_note(stable_exe: &Path, fresh: &str, code: &str) -> String {
    format!(
        "RSC: 探针判 {} 可以覆盖，但 link.exe 随后打不开它（rustc 报的链接错误号 {code}）；\
         探针只回答「我看的那一刻能不能独占打开」，而它到 linker 之间还要写 .rs/.map.json \
         并起 rustc 进程，句柄可以正好落在这一段里。本次换 {fresh} 重试一次（只重试一次，\
         再失败就把两次的输出都端出来）；增量缓存的键含产物名，所以重试那一次会真的重编 rustc。",
        path_text(stable_exe)
    )
}

/// `POST /api/build` → `{exit,rsPath,mapPath,exePath,stdout,stderr,mapped}`
///
/// 走**既有** [`run_build_with`]（含 §15.2 errmap 反映射），不复制流水线；
/// `sink` 收到的文本就是返回给前端的 `stderr`。
///
/// **同一会话内串行**（docs/05 P2-⑩）：见 [`Session::build_slot`]。
///
/// `exit` = **这次点 build 的最终结果**（docs/05 P1-14，口径见 [`merge_run_exit`]）：
/// 编译阶段的码逐字保留，编译成功但产物没交出运行结果时交的是运行期那一档，
/// 所以前端 `r.exit === 0` 这个判据从今往后才真的等价于"构建+运行 OK"。
pub fn build_json(source: &str, mode: BuildMode, session: &Session) -> Json {
    // P2-⑩：整条流水线（写中间文件 → 读回 → rustc → 链接 → 运行 → 回填产物表）
    // 都在会话串行权里跑，握到本函数返回为止。为什么必须整条而不是只圈住读写，
    // 见 [`Session::build_slot`]。
    let _slot = session.build_slot();
    let n = session.builds.fetch_add(1, Ordering::Relaxed) + 1;
    let (mut stem, fallback_note) = pick_stem(session, n);
    let used_stable_name = fallback_note.is_none();

    let mut buf = String::new();
    if let Some(note) = fallback_note {
        buf.push_str(&note);
        buf.push('\n');
    }
    let mut exit = build_at_stem(session, source, mode, &stem, &mut buf);

    // P2-⑨：探针与 linker 之间那一段是**窗口**而不是瞬时状态 —— 句柄在探针之后才出现时，
    // 判据再对也拦不住，只有失败侧的重试能兜。重试**只许一次**（见 linker_retry_code）。
    if let Some(code) = linker_retry_code(used_stable_name, exit, &buf) {
        let stable_exe = session.artifact_dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
        let fresh = format!("{}-{}", session.build_prefix, n);
        buf.push_str(&linker_retry_note(&stable_exe, &fresh, code));
        buf.push('\n');
        stem = fresh;
        exit = build_at_stem(session, source, mode, &stem, &mut buf);
    }

    let exe_path = session.artifact_dir.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
    let rs_path = exe_path.with_extension("rs");
    let map_path = exe_path.with_extension("map.json");

    // `stdout` 要真的**运行**产物再捕获（§16.1：build 的价值在于能跑出结果）。
    let mut run_stdout = String::new();
    exit = merge_run_exit(exit, &exe_path, &mut buf, &mut run_stdout, spawn_product);

    let rs_text = std::fs::read_to_string(&rs_path).ok();
    let map_text = std::fs::read_to_string(&map_path).ok();
    {
        let mut art = session.artifacts();
        art.rs = rs_text;
        art.map = map_text;
        art.stdout = run_stdout.clone();
        art.stderr = buf.clone();
        art.exit = exit;
        art.built = true;
    }

    Json::object(vec![
        field("exit", Json::Int(exit as i64)),
        field("rsPath", Json::text(&path_text(&rs_path))),
        field("mapPath", Json::text(&path_text(&map_path))),
        field("exePath", Json::text(&path_text(&exe_path))),
        field("stdout", Json::text(&run_stdout)),
        field("stderr", Json::text(&buf)),
        field("mapped", Json::Arr(mapped_entries(&buf))),
    ])
}

/// 运行产物那一步读到的东西，从 `std::process::Output` 折成可逐字断言的形状。
///
/// 为什么要自己折：`ExitStatus` 在 std 里**没有公开构造器**，测试拿不到"退出码 101 的那个
/// Output"，于是"产物跑不起来"与"读不到退出码"这两档就没有确定性回归可写。折成普通结构之后，
/// 三档映射都能在这一个函数里钉死，而真实那一步仍走真进程。
struct ProductRun {
    /// `None` = 进程结束了但读不到退出码（POSIX 上被信号终止那一类）。
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// 起产物进程。单独成函数只为给 [`merge_run_exit`] 留一个注入点：
/// "系统拒绝启动这个 exe"那一档**无法**从外部确定性造出来（rustc 成功 ⇒ 那位置上是真镜像；
/// rustc 失败 ⇒ 根本走不到运行步），只能换掉 spawn 本身。
fn spawn_product(exe: &Path) -> std::io::Result<ProductRun> {
    let out = std::process::Command::new(exe).output()?;
    Ok(ProductRun {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

/// 「编译成功、产物却交不出运行结果」那两档映到哪个码。
///
/// 取既有对外表（README 退出码表 / `docs/07` §8）里的 **3 = IO 错误**那一档，
/// 不新增对外码值：这一档本来就是"系统层面没能把事办成"，`Command::output()` 报的
/// `os error 2 / 5` 与"进程结束但没有退出码"都属同一类。
const RUN_NOT_DELIVERED_EXIT: i32 = 3;

/// 把运行期那一步并进 `exit`（docs/05 **P1-14**，口径取 (a)：`exit` = **这次点 build 的最终结果**）。
///
/// 改前两档失败形状只往 `stderr` 追加文本、不回写 `exit`，于是单请求也成立地给出
/// `"exit": 0` + `"stdout": ""`，而前端 `pill.textContent = r.exit === 0 ? "构建+运行 OK" : …`
/// 把它渲染成一枚**绿色**"构建+运行 OK"。现在 `exit` 只可能来自流水线**最后走完的那一步**：
///
/// | 形状 | 追加进 `stderr` 的文本 | `exit` |
/// | --- | --- | --- |
/// | 编译阶段就失败（`compile_exit != 0`） | 原样（rustc / check / 写盘的文本） | **逐字保留** `compile_exit`，且**不运行**产物 |
/// | 产物跑起来、退出码 0 | — | **0** |
/// | 产物跑起来、退出码非 0 | `产物退出码 Some(n)` | **n 逐字透传**（101 = 生成物里的 `panic!`，2 = 入口实参解析失败） |
/// | 系统拒绝启动产物 | `RSC: 运行产物 … 失败: …` | **3**（[`RUN_NOT_DELIVERED_EXIT`]） |
/// | 读不到退出码 | `产物退出码 None（…）` | **3**（同上） |
///
/// 为什么非 0 那一档选透传而不是单开一档定死的码：透传的那个数就是**用户程序自己的码**，
/// 与 README 那张表末尾那句"这张表说的是 `rscel` 自己，产物的码与这张表无关"并不冲突
/// （这个字段从来不是 `rscel` 进程的退出码），而且 `101` 直接指认 panic、`2` 直接指认
/// 入口实参那一格，比"运行失败"这个笼统码能用的地方多。
///
/// **代价，写在契约里**：`1/2/3` 这三个数现在两种来源都能给出（编译阶段 vs 产物自己）。
/// 单看 `exit` 分不出是哪一步，分得开的是同一份响应里的另外两样 —— 编译阶段失败时
/// `stdout` 为空**且没有** `产物退出码` / `运行产物 … 失败` 那行；运行阶段失败时必有其一。
fn merge_run_exit(
    compile_exit: i32,
    exe: &Path,
    buf: &mut String,
    run_stdout: &mut String,
    spawn: impl FnOnce(&Path) -> std::io::Result<ProductRun>,
) -> i32 {
    if compile_exit != 0 {
        return compile_exit;
    }
    match spawn(exe) {
        Ok(run) => {
            *run_stdout = run.stdout;
            if !run.stderr.is_empty() {
                buf.push_str("// 产物运行期 stderr\n");
                buf.push_str(&run.stderr);
            }
            match run.code {
                Some(0) => 0,
                Some(n) => {
                    buf.push_str(&format!("\n产物退出码 Some({n})"));
                    n
                }
                None => {
                    buf.push_str("\n产物退出码 None（读不到退出码，按 IO 错误那一档交 3）");
                    RUN_NOT_DELIVERED_EXIT
                }
            }
        }
        Err(e) => {
            buf.push_str(&format!(
                "RSC: 运行产物 {} 失败: {e}（按 IO 错误那一档交 {RUN_NOT_DELIVERED_EXIT}）",
                path_text(exe)
            ));
            RUN_NOT_DELIVERED_EXIT
        }
    }
}

/// 把 sink 文本里的 RSC-E900 / RSC-E901 行结构化成前端的 `mapped` 列表。
///
/// **为什么解析文本而不是重跑一遍 rustc**：`sink` 是 `run_build_with` 唯一的可注入
/// 出口，想拿 rustc 的 NDJSON 就得复制整条流水线（两份会漂移的 rustc 调用 + srcmap
/// 读法）。这里只把「已反映射的成品文本」切三段，切坏的最多是 `rust_code` 为 null，
/// 不会丢诊断。
fn mapped_entries(stderr: &str) -> Vec<Json> {
    let mut out = Vec::new();
    for line in stderr.lines() {
        let (code, rest) = match line.split_once(": ") {
            Some(pair) => pair,
            None => continue,
        };
        if code != errmap::CODE_MAPPED && code != errmap::CODE_IN_EXTERN {
            continue;
        }
        out.push(Json::object(vec![
            field("code", Json::text(code)),
            field("detail", Json::text(rest)),
            field("rust_code", Json::opt_str(&rust_code_of(rest))),
        ]));
    }
    out
}

/// 从 `error[E0308]: ...` 里取 rustc 自己的码；没有则 `None`。
fn rust_code_of(text: &str) -> Option<String> {
    let start = text.find('[')?;
    let end = text[start..].find(']')? + start;
    let code = &text[start + 1..end];
    let ok = code.len() > 1
        && code.starts_with('E')
        && code[1..].chars().all(|c| c.is_ascii_digit());
    ok.then(|| code.to_string())
}

/// `POST /api/save` → `{ok,message,file}`；`Err(理由)` 由上层出 400。
pub fn save_json(source: &str, file: &str, session: &Session) -> Result<Json, String> {
    let target = save_target(file, session)?;
    std::fs::write(&target, source).map_err(|e| format!("写入 {} 失败: {e}", path_text(&target)))?;
    // 回执印的是 canonical 之后的那一份，不是 `save_target` 原样返回的那一份（`docs/05` P1-34）。
    // 为什么必须换：`target` 在"相对带目录启动"那一格里本身是**相对**的（`session.file` 就是
    // 用户命令行上那串字），前端把它当 `state.file` 存住、下次原样 POST 回来时会被当成
    // "相对写根的名字"再拼一遍写根 —— 实测 400 `目录不存在或不可解析：doc\doc`。
    // 判据两边本来就比 canonical 值（[`save_target`] 第 4、5 条），所以这一步只是把
    // **交回的形状对齐到判据的形状**，写面一格没宽。
    // 写入刚成功却规范化不了的路径不存在（文件此刻就在盘上），所以这里直接 `?`。
    let written = canonical(&target)?;
    *session.last_saved() = Some(written.clone());
    let shown = path_text(&written);
    Ok(Json::object(vec![
        field("ok", Json::Bool(true)),
        field("message", Json::text(&format!("已保存到 {shown}"))),
        field("file", Json::text(&shown)),
    ]))
}

/// 路径白名单：**只允许**写「命令行指定的那个文件」或「工作目录直接下面的 `.rscel`」。
///
/// 这是真安全边界不是提示：浏览器里任何页面都能对 `127.0.0.1` 发 POST（本地服务
/// 本来就靠「不监听外网 + 校验来源」活着），没有这道限制就等于开了一个任意路径写文件
/// 的接口。逐条拒绝并把理由回给前端：
/// 1. 空文件名 → 仅当启动时带了文件才允许（存回它）；
/// 2. 含 NUL、含 `..` 段 → 直接拒。**不做**「先解析再看是否在目录内」的弱验证：
///    `..` 与 symlink 的组合在规范化之前是可绕的，先拒再算才闭环；
/// 3. 后缀必须 `.rscel`（大小写不敏感）；
/// 4. 绝对路径只允许等于启动时指定的那个文件，**或**等于本会话上一次由白名单落成的那个
///    （[`Session::last_saved`]，`docs/05` P1-34 —— 前端把回执 `file` 原样回传，这一格不放行
///    就是"第二次保存必 400"）。这两格都比 canonical 值，而候选值只能由本函数自己产出，
///    所以放行的是"刚才白名单允许写过的那一个文件"，不是"某个目录下的任意文件"；
/// 5. 相对路径拼上工作目录后，父目录必须**已存在**且 canonicalize 后**正好等于**
///    canonicalize 后的工作目录（等于就必然在其内，所以不再另做前缀判断；
///    canonicalize 解掉 symlink，这一步才真的把逃逸堵死）。
pub fn save_target(file: &str, session: &Session) -> Result<PathBuf, String> {
    if file.is_empty() {
        return match &session.file {
            Some(p) => Ok(p.clone()),
            None => Err("没有指定文件名，且本次会话不是从某个 .rscel 文件启动的".to_string()),
        };
    }
    if file.contains('\0') {
        return Err("路径含 NUL 字符".to_string());
    }
    let given = Path::new(file);
    if given.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("路径里不允许 `..`".to_string());
    }
    if !given.extension().map(|e| e.to_string_lossy().eq_ignore_ascii_case("rscel")).unwrap_or(false) {
        return Err(format!("只允许写 `.rscel` 文件：`{file}` 后缀不符"));
    }

    if given.is_absolute() {
        // 比的是 canonical 值（`canonical` 自己就带"必须存在"这层），两格白名单各自独立：
        // 启动文件、以及本会话上一次由白名单落成的那一个（[`Session::last_saved`]，P1-34）。
        let asked = canonical(given)?;
        if let Some(allowed) = session.file.as_deref() {
            if canonical(allowed)? == asked {
                return Ok(given.to_path_buf());
            }
        }
        if session.last_saved().as_deref() == Some(asked.as_path()) {
            return Ok(given.to_path_buf());
        }
        return Err(match session.file.as_deref() {
            Some(allowed) => format!("绝对路径只允许启动时指定的文件：{}", path_text(allowed)),
            None => format!("拒绝绝对路径 `{file}`：本次会话没有指定可写文件"),
        });
    }

    let joined = session.workdir.join(given);
    let parent = joined.parent().ok_or_else(|| format!("`{file}` 没有父目录"))?;
    let root = canonical(&session.workdir)?;
    let real_parent = canonical(parent)
        .map_err(|_| format!("目录不存在或不可解析：`{}`（只能保存到已存在目录下）", path_text(parent)))?;
    if real_parent != root {
        // 两条路径都出自 canonicalize ⇒ Windows 上原本带 `\\?\`；口径见 [`path_text`]（P1-17 取 (b)）。
        return Err(format!(
            "只允许写工作目录 {} **直接**下面的 .rscel（实际解析到 {}）：拒绝",
            path_text(&root),
            path_text(&real_parent)
        ));
    }
    Ok(joined)
}

fn canonical(p: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(p).map_err(|e| format!("规范化路径 {} 失败: {e}", path_text(p)))
}

/// `GET /api/source?kind=rs|map|stdout` → 文本；没有产物时 `None`（上层出 404）。
pub fn artifact_text(session: &Session, kind: &str) -> Option<String> {
    let art = session.artifacts();
    if !art.built {
        return None;
    }
    match kind {
        "rs" => art.rs.clone(),
        "map" => art.map.clone(),
        "stdout" => Some(art.stdout.clone()),
        // 多给一个 stderr：curl 排障时最常问的就是「上次构建到底报了什么」。
        "stderr" => Some(art.stderr.clone()),
        other => Some(format!("RSC: 未知的 kind `{other}`；可用值 rs|map|stdout|stderr")),
    }
}

// ---------------------------------------------------------------- §16.4 报告

/// §16.4 的调用链路报告：默认文本缩进树，`--mermaid` 出 `graph TD`。
///
/// 直接复用 `rscel_check::topology`（**不再走一遍 gen**）；只在这里包一层
/// 「警告级风险点」—— §16.4 要求标注 force read with 于 POD 之类的风险，
/// 而那批判定是 check 的 W060/W002/W001 诊断，topology 有意不重复实现。
///
/// **诊断由调用方给**（docs/05 P2-⑤）：这里过去自己再跑一遍 `check_program`，然后
/// 用一句手抄的 `format!("RSC-W{:03}: …")` 排版 —— 那是同一份 check 诊断的第三套文本
/// （`check`/`build` 走 [`crate::diag_print::format_diag`]，`graph`/`trace` 的 stderr 走
/// parser 的 `Diagnostic::render`）。手抄那一套**丢了两样东西**：`detail`（「目标可接收的
/// 键：[…]」这半句整条消失）和行列（只有 `位置: main`）。现在风险点行由同一个
/// [`crate::diag_print::format_diags`] 出，且拿的就是调用方渲染 stderr 用的那一份诊断 ——
/// 同一次 `rscel graph` 里同一条告警在 stdout 和 stderr 上逐字相同（只差风险点那节的
/// 两空格缩进）。码串的位数自 2026-10-15 起两族统一为三位（`docs/05` P1-11 裁定取 (a)）。
pub fn report(program: &Program, dsl_display: &str, diagnostics: &[Diagnostic], mermaid: bool) -> String {
    let topo = topology::topology_of(program);
    if mermaid {
        return topology::to_mermaid(&topo);
    }
    let mut s = topology::to_text_report(&topo);
    let warnings: Vec<Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .cloned()
        .collect();
    let warnings = crate::diag_print::format_diags(dsl_display, &warnings);
    // 图上的形状风险（fire-and-forget 这类不是诊断的问题）也在同一节里给出来。
    let mut risks: Vec<String> = Vec::new();
    for n in &topo.nodes {
        for r in &n.risks {
            risks.push(format!("{}: {r}", n.name));
        }
    }
    s.push_str("\n风险点:\n");
    if warnings.is_empty() && risks.is_empty() {
        s.push_str("  无\n");
    }
    for w in &warnings {
        s.push_str(&format!("  {w}\n"));
    }
    for r in &risks {
        s.push_str(&format!("  ⚠ {r}\n"));
    }
    s
}

/// Cell 是否会生成 `async fn`：判据 = **透传 Rust 文本里出现 `.await`**
/// （只有真用了 await 的 Cell 才付 future 状态机的代价）。
///
/// 为什么不复用 gen 的判定：`rscel-gen` 的 codegen 正在被并发修改，而且为了一个
/// 展示字段去依赖生成器内部函数会把 cli → gen 的耦合面扩大。
pub fn needs_async(program: &Program, cell: &str) -> bool {
    program.cell(cell).map(|c| stmts_have_await(&c.body)).unwrap_or(false)
}

fn stmts_have_await(body: &[Stmt]) -> bool {
    body.iter().any(stmt_has_await)
}

fn stmt_has_await(s: &Stmt) -> bool {
    match s {
        Stmt::RawRust(r) => r.text.contains(".await"),
        Stmt::ExternRustBlock { body, .. } => body.text.contains(".await"),
        Stmt::RustBlock { block } => block.parts.iter().any(|p| match p {
            RawBlockPart::Text(t) => t.text.contains(".await"),
            RawBlockPart::Stmt(inner) => stmt_has_await(inner),
        }),
        _ => false,
    }
}

/// 给 `rscel trace` / `/api/trace` 的 help 文本与 serve 路由用的默认上限。
pub const DEFAULT_MAX_ITEMS: usize = trace::DEFAULT_MAX_ITEMS;

#[cfg(test)]
mod tests {
    use super::*;
    // 下面两条测的是 `report` 与 check 层渲染器的**同形**关系，被测样本刻意不含类型冲突
    // （两个 receive 键都写了注解），所以这里留在 `check_program` 上：把 `check_all` 混进来
    // 只会让"风险点 = warning 级"这条判据多一个不相干的变量。
    use rscel_check::check_program;

    const LEGAL: &str = "cell main;\nreceive();\njump a go with(1 -> x);\n\ncell a;\nreceive(x: i64);\nexit go with(x -> y);\n";

    /// 入口有一个 `receive(n: i64)` + 两条阈值不同的 `when`（`n > 1` / `n > 100`）：
    /// 与 `cli_smoke::TRACE_ARG_SRC` 同一份形状，所以页面读数与终端读数可以逐字对。
    const TRACE_ARGS_SRC: &str = r#"entry main;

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

    fn session_in(dir: PathBuf) -> Session {
        Session {
            file: None,
            source: String::new(),
            workdir: dir.clone(),
            artifact_dir: dir,
            build_prefix: "t".to_string(),
            builds: AtomicUsize::new(0),
            artifacts: Mutex::new(Artifacts::default()),
            build_serial: Mutex::new(()),
            last_saved: Mutex::new(None),
        }
    }

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rscel-api-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// P1-9 (a)：写根默认跟着**文档自己的父目录**走，不再是进程 cwd。
    /// 这一条只判路径形状（不碰文件系统），真落盘那一格由下面那条端到端用例钉。
    #[test]
    fn default_workdir_follows_the_document_parent() {
        assert_eq!(
            default_workdir(Some(Path::new("/tmp/doc/a.rscel"))).unwrap(),
            PathBuf::from("/tmp/doc"),
            "绝对路径 ⇒ 字面父目录"
        );
        assert_eq!(
            default_workdir(Some(Path::new("target/scratch/doc/a.rscel"))).unwrap(),
            PathBuf::from("target/scratch/doc"),
            "带目录的相对路径同样取父目录，且不 canonicalize（横幅要能读）"
        );
        // 裸文件名的父目录是空串 ⇒ 文档本来就在 cwd 里，两种口径重合
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(default_workdir(Some(Path::new("a.rscel"))).unwrap(), cwd, "裸文件名必须落回 cwd 而不是空路径");
        assert_eq!(default_workdir(None).unwrap(), cwd, "不带文件启动仍用 cwd");
    }

    /// 端到端那一格：`Session::new` 真的读文档，所以这份要落盘。
    /// 白名单的**两格**都在这里核：父目录内可写、越界仍拒（裁定点名要补的就是这两格）。
    /// 为什么上面那条判形状的用例不够：2026-10-15 的撤除打靶实测——把 `Session::new` 里
    /// 那一行换回 `current_dir()` 时，只判形状的那条**照样绿**，接线错在视野里消失了。
    #[test]
    fn a_document_without_a_workdir_saves_next_to_itself() {
        let dir = tempdir("workdir-defaults-to-doc-parent");
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, LEGAL).unwrap();
        let session = Session::new(Some(doc.clone()), None).unwrap();
        assert_eq!(session.workdir, dir, "写根就是文档的父目录");

        let target = save_target("brand_new.rscel", &session).unwrap();
        assert_eq!(target, dir.join("brand_new.rscel"), "新建文件必须落在文档旁边");
        // 存回文档本身（空文件名 = 启动时那个文件）这条没被改动影响
        assert_eq!(save_target("", &session).unwrap(), doc);
        // 拒绝面一个字没变：`..` 与「只许直接下面」的子目录
        assert!(save_target("../evil.rscel", &session).is_err(), "`..` 仍拒");
        std::fs::create_dir_all(dir.join("inside")).unwrap();
        assert!(save_target("inside/inner.rscel", &session).is_err(), "写根的子目录仍拒");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P1-17 的两步改写在字符串层面各自判一次（`path_text` 里那半步是 `cfg!(windows)` 的，
    /// 所以判"剥什么、换成什么"必须走这两个纯函数，否则一台非 Windows 机器上整条用例空转）。
    #[test]
    fn path_text_peels_the_verbatim_prefix_and_unifies_separators() {
        assert_eq!(strip_verbatim(r"\\?\C:\proj\doc"), r"C:\proj\doc", "canonicalize 出来那个前缀必须剥掉");
        assert_eq!(
            strip_verbatim(r"\\?\UNC\fileserver\share\doc"),
            r"\\fileserver\share\doc",
            r"UNC 那一支剥成 `\\server\share`，不能把服务器名也吃掉"
        );
        assert_eq!(strip_verbatim(r"\\.\PhysicalDrive0"), r"\\.\PhysicalDrive0", "设备名前缀不是 canonicalize 的形状，原样留");
        assert_eq!(strip_verbatim("/srv/proj/doc"), "/srv/proj/doc", "POSIX 形状一字不动");
        // `\\?\` 只有出现在**开头**才算前缀：中间那个 `?` 是合法文件名字符
        assert_eq!(strip_verbatim(r"C:\a\\\?\b"), r"C:\a\\\?\b", "前缀只在开头生效");
        assert_eq!(unify_windows_separators("D:/proj/doc"), r"D:\proj\doc", r"分隔符统一成 `\`");

        // 整体形状：Windows 上两半步连起来，非 Windows 上必须是**恒等**（那里 `/` 是唯一分隔符、
        // `\\?\` 是一个合法文件名，动了就造出一个不存在的路径）。
        let weird = Path::new(r"\\?\C:/proj/doc");
        let got = path_text(weird);
        if cfg!(windows) {
            assert_eq!(got, r"C:\proj\doc", "Windows：前缀剥掉、`/` 全换成 `\\`");
        } else {
            assert_eq!(got, r"\\?\C:/proj/doc", "非 Windows：一字不动");
        }
    }

    /// P1-17 那一格的形状：`inside/` **预先建好**（不然红在「目录不存在」那一条，用的不是
    /// canonical 值）、文件名带子目录 ⇒ 走到拒绝文案这一支。
    /// 断的是**逐字整条消息**：改前臂这里带两处 `\\?\`（2026-10-15 登记时实测、本批
    /// `scripts/bench/save_path_text.sh` 在改前二进制上又量到一次），用户既抄不下来也粘不进资源管理器。
    #[test]
    fn a_rejected_save_prints_the_two_compared_paths_without_the_verbatim_prefix() {
        let dir = tempdir("p117-reject-text");
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, LEGAL).unwrap();
        std::fs::create_dir_all(dir.join("inside")).unwrap();
        let session = Session::new(Some(doc), None).unwrap();

        let msg = save_target("inside/inner.rscel", &session).expect_err("写根子目录必须仍拒");
        assert!(!msg.contains(r"\\?\"), "拒绝文案里不许再出现 verbatim 前缀，实测：{msg}");
        let root_text = path_text(&std::fs::canonicalize(&dir).unwrap());
        let inside_text = path_text(&std::fs::canonicalize(dir.join("inside")).unwrap());
        // 整条逐字比 ⇒ 钉住 (b) 那个裁定值：**印的是判据实际比过的 canonical 值**（剥前缀之后），
        // 而不是"用户以为的根"（候选 (a)）。
        assert_eq!(
            msg,
            format!("只允许写工作目录 {root_text} **直接**下面的 .rscel（实际解析到 {inside_text}）：拒绝"),
            "两条路径都出自 canonicalize；拒绝口径本身一字未改"
        );
        if cfg!(windows) {
            assert!(!msg.contains('/'), "Windows 上这条消息只该有一套分隔符，实测：{msg}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 同格的第二件事（条目明写"别只改一半"）：`/api/save` 成功那一路印的
    /// 「已保存到 …」与 `file` 字段。改前实测 `D:/…/doc\brand_new.rscel` ——
    /// 写根取自命令行那份字面父目录（`/`），`Path::join` 在末尾接出 `\`。
    #[test]
    fn the_saved_to_message_and_the_file_field_use_one_separator_set() {
        let dir = tempdir("p117-save-text");
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, LEGAL).unwrap();
        // 命令行形状 = 用户把绝对路径里的分隔符敲成 `/`（本批在残留的 stress 服务命令行里实测到同一形状）
        let slashed = doc.to_string_lossy().replace('\\', "/");
        let session = Session::new(Some(PathBuf::from(&slashed)), None).unwrap();

        let r = save_json(LEGAL, "brand_new.rscel", &session).expect("文档旁边的新文件必须允许");
        let message = str_field(&r, "message").expect("message 是字符串字段");
        let file = str_field(&r, "file").expect("file 是字符串字段");
        assert_eq!(message, format!("已保存到 {file}"), "两处印的必须是同一个位置");
        assert!(!file.contains(r"\\?\"), "保存回执里不许带 verbatim 前缀，实测：{file}");
        assert!(
            !(file.contains('/') && file.contains('\\')),
            "同一条回执里不许混着印两种分隔符，实测：{file}"
        );
        // 文案的用途是"用户照着这串字能找到那个文件"⇒ 直接拿印出去的文本回读文件系统
        let written = PathBuf::from(&file);
        assert!(written.is_absolute(), "回执必须是绝对路径（前端把它当 state.file 回传），实测：{file}");
        assert_eq!(std::fs::read_to_string(&written).unwrap(), LEGAL, "印出去的那串字必须指得着真文件");
        if cfg!(windows) {
            assert!(file.contains('\\') && !file.contains('/'), "Windows 上统一成 `\\`，实测：{file}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 拒绝面里**没被条目点名**的那一支（绝对路径那一格）也走同一套口径：
    /// 它印的是启动文档的位置，而启动文档与横幅、与 `file` 字段是用户拼在一起读的。
    #[test]
    fn the_absolute_rejection_echoes_the_startup_document_in_the_same_shape() {
        let dir = tempdir("p117-absolute-text");
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, LEGAL).unwrap();
        let other = dir.join("other.rscel");
        // 绝对路径那一支是**先 canonicalize 两边再比**，文件不存在会红在「规范化路径 … 失败」，
        // 走不到"只允许启动时指定的文件"这一条 ⇒ 夹具必须把被拒的那份也落盘。
        std::fs::write(&other, LEGAL).unwrap();
        let slashed = doc.to_string_lossy().replace('\\', "/");
        let session = Session::new(Some(PathBuf::from(&slashed)), None).unwrap();

        let asked = other.to_string_lossy().replace('\\', "/");
        let msg = save_target(&asked, &session).expect_err("别的绝对路径必须仍拒");
        assert!(msg.starts_with("绝对路径只允许启动时指定的文件："), "拒绝口径一字未改，实测：{msg}");
        let echoed = msg.strip_prefix("绝对路径只允许启动时指定的文件：").unwrap();
        assert_eq!(echoed, path_text(&doc), "印的是启动文档的位置，形状与横幅同一套");
        assert!(!echoed.contains(r"\\?\"), "实测：{msg}");
        if cfg!(windows) {
            assert!(!echoed.contains('/'), "Windows 上这条消息只该有一套分隔符，实测：{msg}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ------------------------------------------------------------ 回执闭环（P1-34）

    /// `docs/05` P1-34 的**反向闸门**（条目明写"否则就是把白名单做没了"）：
    /// [`Session::last_saved`] 只放行"本会话刚刚由白名单落成的那一个文件"，
    /// 同一目录里另一个 `.rscel` —— 后缀对、目录对、绝对形状对 —— 必须照样拒。
    #[test]
    fn the_last_saved_slot_does_not_open_its_neighbours() {
        let dir = tempdir("p134-neighbours");
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, LEGAL).unwrap();
        let other = dir.join("other.rscel");
        // 夹具必须把被拒的那份也落盘：绝对路径那一支先 canonicalize 两边，
        // 文件不在盘上会红在「规范化路径 … 失败」而不是红在判据本身（同 P1-17 那格的教训）。
        std::fs::write(&other, "SENTINEL").unwrap();
        let session = Session::new(Some(doc.clone()), None).unwrap();

        let first = save_json(LEGAL, "brand_new.rscel", &session).expect("写根直接下面的新文件必须允许");
        let receipt = str_field(&first, "file").expect("file 字段要在");
        assert!(
            save_json(LEGAL, &receipt, &session).is_ok(),
            "把回执原样 POST 回去必须放行（这就是第二次保存必 400 那一格），实测：{receipt}"
        );

        let msg = save_target(&other.to_string_lossy(), &session).expect_err("邻居绝对路径必须仍拒");
        assert!(msg.starts_with("绝对路径只允许启动时指定的文件："), "拒绝口径一字未改，实测：{msg}");
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "SENTINEL", "被拒的那一格绝不能已经写了文件");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `last_saved` 是**会话内存态**：新一个 Session（等价于重启 `rscel edit`）不能继承
    /// 上一次会话落成的目标 —— 否则这条放行会顺着临时目录里的旧文件一路漂着放宽。
    #[test]
    fn a_fresh_session_does_not_inherit_a_previous_one_s_saved_target() {
        let dir = tempdir("p134-across-sessions");
        let doc = dir.join("named.rscel");
        std::fs::write(&doc, LEGAL).unwrap();
        let first = Session::new(Some(doc.clone()), None).unwrap();
        let receipt = str_field(&save_json(LEGAL, "brand_new.rscel", &first).unwrap(), "file").unwrap();

        let second = Session::new(Some(doc.clone()), None).unwrap();
        let msg = save_target(&receipt, &second).expect_err("新会话没有理由认上一会话写过的文件");
        assert!(msg.starts_with("绝对路径只允许启动时指定的文件："), "实测：{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 不带文档启动（`rscel edit` 只有内置样例）那一支：`session.file` 是 `None`，
    /// 放行只能靠 `last_saved`；而它为空时的拒绝文案一字没动。
    #[test]
    fn a_session_without_a_document_still_accepts_its_own_save_receipt() {
        let dir = tempdir("p134-no-doc");
        let session = session_in(dir.clone());
        let receipt = str_field(&save_json(LEGAL, "brand_new.rscel", &session).unwrap(), "file")
            .expect("file 字段要在");
        assert!(
            save_json(LEGAL, &receipt, &session).is_ok(),
            "没有启动文档的会话也要能接着改自己刚存的那份"
        );

        let fresh = session_in(dir.clone());
        let msg = save_target(&receipt, &fresh).expect_err("没有落成记录的会话不能认绝对路径");
        assert_eq!(msg, format!("拒绝绝对路径 `{receipt}`：本次会话没有指定可写文件"), "文案一字未改，实测：{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `initial_file_text` 的回落那一支（判据是"回显不能把服务弄挂"，不是路径真在哪）：
    /// 文档不在盘上时交回原样那串字，而不是空字段、更不是错误。
    #[test]
    fn initial_file_text_falls_back_when_the_document_cannot_be_resolved() {
        let dir = tempdir("p134-gone-doc");
        // 直接构造 Session：`Session::new` 读不到文件会当场失败，而这一格判的正是
        // "文档已经没了"这种 `Session::new` 走不到的状态 ⇒ 只能手工搭。
        let mut session = session_in(dir.clone());
        let missing = dir.join("gone.rscel");
        session.file = Some(missing.clone());
        let json = initial_json(&session);
        assert_eq!(
            str_field(&json, "file").as_deref(),
            Some(path_text(&missing).as_str()),
            "解不开的路径要原样回显（仍然走 `path_text` 那一套形状），不能把 file 弄成 null"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stable_artifact_name_is_used_while_the_previous_one_is_replacable() {
        let dir = tempdir("stem-stable");
        // 上一批测试可能留着一个真产物在同一个临时目录里，先清掉才能判"首次构建"。
        let _ = std::fs::remove_file(dir.join("t-last.exe"));
        let _ = std::fs::remove_dir_all(dir.join("t-last.exe"));
        let session = session_in(dir.clone());
        let (stem, note) = pick_stem(&session, 3);
        assert_eq!(stem, "t-last", "能覆盖就必须用稳定名（缓存键含产物名）");
        assert!(note.is_none(), "没退路就不该有说明：{note:?}");
    }

    #[test]
    fn an_unwritable_stable_exe_falls_back_to_the_incrementing_name_and_says_why() {
        let dir = tempdir("stem-locked");
        let blocker = dir.join("t-last.exe");
        let _ = std::fs::remove_file(&blocker);
        // 用一个同名**目录**当"这个位置写不进去"的证据：以写方式打开目录在两个平台上都失败，
        // 所以这条判据不依赖 Windows 的共享掩码语义（那一格由下面那条句柄测试单独钉，
        // 它是确定性的 —— 拿着句柄的就是同一个进程的另一处，不需要真起进程赌调度）。
        std::fs::create_dir_all(&blocker).unwrap();
        let session = session_in(dir.clone());
        let (stem, note) = pick_stem(&session, 7);
        assert_eq!(stem, "t-7", "写不进去时必须退回递增名，而不是让 rustc 撞墙");
        let note = note.expect("退回必须说清楚，不能静默换名");
        assert!(note.contains("写不进去") && note.contains("重编 rustc"), "{note}");
        std::fs::remove_dir(&blocker).unwrap();
    }

    /// P2-⑦ 的那一格：**别的进程（或本进程另一处）正以 std 默认共享位读这个 exe**。
    ///
    /// 旧判据在这里说"能覆盖"，而 `link.exe` 用 `dwShareMode = 0` 打开同一位置必然失败
    /// （实测 `rustc` 退 2 + `linking with \`link.exe\` failed: exit code: 1104`，
    /// 见 `docs/05` P2-⑦ 的形状表）⇒ 编辑器的"run 完立刻 build"就是那样红的。
    /// 这条测试不需要真起进程、也不需要赌调度：同进程里拿着一个 `File` 句柄就是同一个 OS 句柄，
    /// 共享检查跨线程一样生效，所以它是**确定性**的。
    ///
    /// 只在 Windows 上存在这一语义（POSIX 没有共享掩码），所以整条 `cfg(windows)`；
    /// 非 Windows 侧的判据就是 `write` 打开，那一半由上面那条目录测试钉着。
    #[test]
    #[cfg(windows)]
    fn an_exe_held_open_with_the_default_share_mask_is_not_replacable_by_the_linker() {
        let dir = tempdir("stem-shared");
        let blocker = dir.join("t-last.exe");
        let _ = std::fs::remove_file(&blocker);
        std::fs::write(&blocker, b"MZ-not-a-real-exe").unwrap();

        // std 的 `File::open` 交出的 share 掩码是 READ|WRITE|DELETE：写访问放行，
        // 所以"以写方式打开"成功，而 linker 那种不给共享位的打开失败。
        // 句柄只要还活着（跨线程、跨进程都一样）就必须被判成"这个位置写不进去"。
        let held = std::fs::File::open(&blocker).unwrap();

        let session = session_in(dir.clone());
        let (stem, note) = pick_stem(&session, 4);
        assert_eq!(stem, "t-4", "拿着共享句柄时 linker 写不进去，必须退回递增名");
        let note = note.expect("退回必须说清楚，不能静默换名");
        assert!(note.contains("写不进去") && note.contains("重编 rustc"), "{note}");

        // 句柄一放就要回到稳定名（这正是"下一次构建若产物已释放就会回到稳定名"的承诺）。
        drop(held);
        let (back, none) = pick_stem(&session, 5);
        assert_eq!(back, "t-last", "释放后必须回到稳定名，否则缓存收益就没了");
        assert!(none.is_none(), "{none:?}");
        let _ = std::fs::remove_file(&blocker);
    }

    /// 判据本身不许改动文件内容（`OPEN_EXISTING`，不带 `create`/`truncate`）：
    /// 探一次就把上一次的产物截成 0 字节，等于退路没走成先把用户的可执行文件毁了。
    #[test]
    fn the_probe_does_not_alter_the_file_it_is_only_asking_about() {
        let dir = tempdir("stem-readonly-probe");
        let target = dir.join("t-last.exe");
        let _ = std::fs::remove_file(&target);
        std::fs::write(&target, b"keep me intact").unwrap();
        assert!(exe_replacement_blocked(&target).is_none(), "空闲文件位置该判可覆盖");
        assert_eq!(std::fs::read(&target).unwrap(), b"keep me intact", "探针不许碰内容");
        let _ = std::fs::remove_file(&target);
    }

    // ------------------------------------------------------------ P2-⑨ 换名重试

    /// P2-⑦ 的留档行（`docs/05` ③d 那三行的第一行）。
    const LINKER_HELD_LINE: &str =
        "rustc（编译器汇总信息，无源码位置）: error: linking with `link.exe` failed: exit code: 1104";

    #[test]
    fn the_linker_retry_needs_all_three_conditions() {
        // 三条合取：稳定名 + rustc 退 2 + 输出里真有那一行。
        assert_eq!(linker_retry_code(true, 2, LINKER_HELD_LINE), Some("1104"));
        // ① 已经走过"探针判写不进去 → 递增名"那一步的构建不再重试（递增名每个构建号只有一个）。
        assert_eq!(linker_retry_code(false, 2, LINKER_HELD_LINE), None);
        // ② 退 3 是我们这边的 IO/参数失败，换名解决不了。
        assert_eq!(linker_retry_code(true, 3, LINKER_HELD_LINE), None);
        assert_eq!(linker_retry_code(true, 0, LINKER_HELD_LINE), None);
        // ③ 普通的 rustc 失败（没有那一行）绝不重试 —— 那会把真错误降级成"换个名字再试一次"。
        assert_eq!(linker_retry_code(true, 2, "RSC-E900: rustc 编译错误: E0308"), None);
        assert_eq!(linker_retry_code(true, 2, ""), None);
    }

    #[test]
    fn the_linker_retry_note_names_the_path_the_code_and_the_cost() {
        let note = linker_retry_note(Path::new("C:/tmp/edit-1-2-3-last.exe"), "edit-1-2-3-9", "1104");
        // 点名稳定名：rustc 那句里没有文件名，能点名的只有"我们自己传给 -o 的那个路径"。
        assert!(note.contains("edit-1-2-3-last.exe"), "{note}");
        assert!(note.contains("1104"), "要带上 rustc 的链接错误号: {note}");
        assert!(note.contains("edit-1-2-3-9"), "要说清换成了谁: {note}");
        assert!(note.contains("只重试一次"), "必须写明只此一次: {note}");
        assert!(note.contains("重编 rustc"), "必须写明代价（缓存键含产物名）: {note}");
    }

    /// 取 `/api/build` 返回里的一个字符串字段（`crate::json::Json` 是写出器，没有 getter）。
    fn str_field(json: &Json, name: &str) -> Option<String> {
        let Json::Obj(fields) = json else { return None };
        fields.iter().find(|(k, _)| k == name).and_then(|(_, v)| match v {
            Json::Str(s) => Some(s.clone()),
            _ => None,
        })
    }

    /// 取整数字段。
    fn int_field(json: &Json, name: &str) -> Option<i64> {
        let Json::Obj(fields) = json else { return None };
        fields.iter().find(|(k, _)| k == name).and_then(|(_, v)| match v {
            Json::Int(i) => Some(*i),
            _ => None,
        })
    }

    /// **真 rustc 的负例**：编译因代码本身而失败时，构建必须留在稳定名上，
    /// 一行"重试"都不许出。这一格是 P2-⑨ 的误报面 —— 换名重跑一个真错误只是白烧一次 rustc，
    /// 而且会把用户的注意力从错误本身引开。
    #[test]
    fn a_real_compile_error_does_not_trigger_the_linker_retry() {
        let dir = tempdir("linker-retry-negative");
        let session = session_in(dir.clone());
        let src = "cell main;\nreceive();\nlet bad: i64 = \"字符串\";\nexit go with();\n";
        let r = build_json(src, BuildMode::Debug, &session);
        let err = str_field(&r, "stderr").expect("stderr");
        assert_eq!(int_field(&r, "exit"), Some(2), "rustc 失败该退 2，stderr:\n{err}");
        assert!(err.contains("RSC-E900"), "该走反映射，stderr:\n{err}");
        assert!(!err.contains("重试一次"), "普通编译失败不许换名重试，stderr:\n{err}");
        let exe = str_field(&r, "exePath").expect("exePath");
        assert!(exe.ends_with("-last.exe"), "失败的那一次仍该落在稳定名上: {exe}");
    }

    /// P2-⑨ 的正向端到端：**句柄在探针之后才出现**，linker 打不开输出文件，构建必须换名重跑并成功。
    ///
    /// 这一格不是"探针判写不进去"那一族（那一族由 ⑦ 的三条测试钉着）—— 探针问的是
    /// 「我看的那一刻能不能独占打开」，而它到 `link.exe` 之间还要写 `.rs`/`.map.json` 并起
    /// rustc 进程，句柄正好落在中间时判据再对也拦不住（`docs/05` P2-⑨）。
    ///
    /// 台子怎么把那个窗口钉住的：`.rs` 是 `run_build_with` 在 `pick_stem` **之后**才写的
    /// （gen 落盘 → 缓存查询 → 起 rustc → link），所以"看见 `t-last.rs` 出现"就等价于
    /// "探针已经问完了、linker 还没开"。另一条线程就在这一刻用 `File::create` 占住
    /// `t-last.exe`：std 交出的共享位是 READ|WRITE|DELETE，而 `link.exe` 用 `dwShareMode = 0`
    /// 打开同一位置，按 Windows 的双向共享检查必然失败 ⇒ 真 `LNK1104`。
    /// **我们赢的窗口是一次编译的长度（实测 0.2–0.7 s），不是亚毫秒级的调度运气**；
    /// 万一线程被饿住没抢到，这条测试会**响**（不会假绿）：那种场合构建落在稳定名上、
    /// 走的是 ⑦ 的退路，断言里点名了这一点。等待带 20 s 上限并交出 `mpsc` 句柄，
    /// 绝不写"没有兜底的等"（`docs/05` P2-⑪ 就是这条规矩的来源）。
    ///
    /// 只在 Windows 上有共享掩码这一语义（POSIX 上以写打开不会失败），整条 `cfg(windows)`。
    #[test]
    #[cfg(windows)]
    fn a_handle_appearing_after_the_probe_is_caught_by_the_linker_retry() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let dir = tempdir("linker-retry-positive");
        // 稳定名的位置必须**空着**，探针才会判"能覆盖"（上一轮留下的产物会直接被 ⑦ 的判据拦下）。
        let stable_exe = dir.join("t-last.exe");
        let stable_rs = dir.join("t-last.rs");
        let _ = std::fs::remove_file(&stable_exe);
        let _ = std::fs::remove_file(&stable_rs);

        let (tx, rx) = mpsc::channel::<std::fs::File>();
        let (watch, target) = (stable_rs.clone(), stable_exe.clone());
        let holder = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !watch.exists() {
                if Instant::now() >= deadline {
                    return; // 没等到就收手：让主线程的断言去响，不留一个无兜底的等。
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            if let Ok(f) = std::fs::File::create(&target) {
                let _ = tx.send(f); // 接收端 drop 时才放开句柄。
            }
        });

        let src = "cell main;\nreceive();\njump a go with(6 -> x);\n\ncell a;\nreceive(x);\nout(\"edited=\", x);\nexit go with();\n";
        let session = session_in(dir.clone());
        let r = build_json(src, BuildMode::Debug, &session);
        let err = str_field(&r, "stderr").expect("stderr");
        let exit = int_field(&r, "exit");
        let exe = str_field(&r, "exePath").expect("exePath");
        let out = str_field(&r, "stdout").expect("stdout");

        // 句柄交回主线程后才开始断言；任何一条 panic 都会把这个局部变量一起 drop 掉，
        // 于是占位自动释放，不会在机器上留一个锁着的 exe。
        let held = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(f) => f,
            Err(e) => panic!(
                "占位线程没能在探针与 linker 之间拿到句柄（构造失效，不是产品行为）；\
                 stderr:\n{err}\n接收失败: {e}"
            ),
        };
        assert_eq!(exit, Some(0), "换名重试之后构建必须成功，stderr:\n{err}");
        assert!(
            err.contains("error: linking with `link.exe` failed: exit code: 1104"),
            "第一次尝试的 linker 原文必须端出来，否则这一格测的不是 P2-⑨:\n{err}"
        );
        assert!(err.contains("重试一次"), "必须说出这是换名重试:\n{err}");
        assert!(err.contains("t-last.exe"), "必须点名被占住的那个位置:\n{err}");
        assert!(!err.contains("写不进去"), "探针判的是能覆盖，走的不该是 ⑦ 的那条退路:\n{err}");
        assert!(!exe.ends_with("-last.exe"), "重试成功后该落在递增名上: {exe}");
        assert!(out.contains('6'), "重试那一次必须真编真跑出这份源的结果: {out:?}");
        assert_eq!(
            err.matches("随后打不开它").count(),
            1,
            "重试只许一次；出现第二次说明逻辑走岔了:\n{err}"
        );
        drop(held);
        let _ = std::fs::remove_file(&stable_exe);
        let _ = std::fs::remove_file(&stable_rs);
        let _ = holder.join();
    }

    #[test]
    fn check_json_reports_dsl_line_not_generated_rust_line() {
        // `jump ghost` 的目标不存在（E042 类），诊断必须落在源文件第 3 行。
        let bad = "cell main;\nreceive();\njump ghost go with(1 -> x);\n";
        let text = check_json(bad).to_pretty();
        assert!(text.contains("\"errors\": 1"), "{text}");
        assert!(text.contains("\"line\": 3"), "必须给 DSL 行号：{text}");
        assert!(text.contains("\"col\": 1"), "{text}");
        assert!(text.contains("ghost"), "{text}");
    }

    #[test]
    fn check_json_legal_program_has_zero_errors_and_counts_cells() {
        let text = check_json(LEGAL).to_pretty();
        assert!(text.contains("\"errors\": 0"), "{text}");
        assert!(text.contains("\"cells\": 2"), "{text}");
        assert!(text.contains("\"diagnostics\": []"), "{text}");
    }

    #[test]
    fn graph_json_field_names_match_editor_contract() {
        let text = graph_json(LEGAL).to_pretty();
        for key in [
            "\"entry\"", "\"nodes\"", "\"edges\"", "\"groups\"", "\"name\"", "\"line\"", "\"cols\"",
            "\"receive\"", "\"outputs\"", "\"is_entry\"", "\"needs_async\"", "\"terminal\"", "\"kind\"",
            "\"mode\"", "\"keys\"", "\"group\"", "\"limit\"", "\"cond\"", "\"over\"", "\"stmt\"",
        ] {
            assert!(text.contains(key), "缺字段 {key}:\n{text}");
        }
        assert!(text.contains("\"to\": \"a\""), "{text}");
        assert!(text.contains("\"kind\": \"plain\""), "{text}");
    }

    #[test]
    fn trace_json_exposes_the_documented_step_shape() {
        let text = trace_json(LEGAL, 4, "").to_pretty();
        for key in ["\"steps\"", "\"seq\"", "\"cell\"", "\"packet\"", "\"died\"", "\"notes\"", "\"kind\"", "\"value\""] {
            assert!(text.contains(key), "缺字段 {key}:\n{text}");
        }
        assert!(text.contains("\"kind\": \"exit\""), "{text}");
        assert!(text.contains("\"seq\": 1"), "{text}");
    }

    #[test]
    fn trace_of_unparsable_source_says_so_instead_of_empty_success() {
        let t = trace::trace_program(&parse_program("cell main;\nreceive(", 0).program, &trace_opts(4, &[]));
        let json = trace_of_json(&t).to_pretty();
        assert!(json.contains("\"steps\": []"), "{json}");
        // 空 steps + 空 notes 就是「静默降级」，这条断言把它钉死。
        assert!(!t.notes.is_empty(), "parse 失败必须有说明");
    }

    /// P2-⑲：`args` 文本框 → `TraceOptions.entry_args` 这根通道本身。
    ///
    /// 为什么钉「同一个键的两种写法读数逐字相同」而不是只钉「给了 args 就出 5」：
    /// 前者是**结构**断言 —— 一旦 `/api/trace` 又把实参丢掉（走 `..Default::default()`
    /// 那条 `entry_args` 为空的路径），带 `n=5` 的那一次会退回 `(unbound)`，两边立刻不同形；
    /// 而单看"出 5"很容易被将来某处改成硬编码塞值蒙过去。
    #[test]
    fn trace_json_places_entry_args_passed_as_page_text() {
        let named = trace_json(TRACE_ARGS_SRC, 4, "n=5").to_pretty();
        assert!(named.contains("\"value\": \"5\""), "具名实参要落进 receive 键 n：{named}");
        assert!(named.contains("\"cell\": \"a\""), "n>1 判真该进 a：{named}");
        assert!(!named.contains("\"cell\": \"b\""), "n=5 时 n>100 判假，b 不许出现在链路里：{named}");

        // 裸值按 receive 顺序落进 0 号槽（= n），与写 `n=5` 等价。
        let positional = trace_json(TRACE_ARGS_SRC, 4, "5").to_pretty();
        assert_eq!(named, positional, "具名与位置落到同一个槽 ⇒ 两条链路必须逐字相同");

        // 不给 args ⇒ 入口键全未传值，且**点名**是哪一列没传（不是静默少一条链路）。
        let none = trace_json(TRACE_ARGS_SRC, 4, "").to_pretty();
        assert!(none.contains(trace::UNBOUND), "未传值要显示 {}：{none}", trace::UNBOUND);
        assert!(none.contains("未传值的 receive 键"), "末尾说明要点名：{none}");
    }

    /// `args` 串的切分口径：ASCII 空白与逗号都是分隔符，空段丢掉。
    ///
    /// 钉这一格是因为它是页面独有的那一截（终端是 argv，一个 `--arg` 一个串）：
    /// 逗号/空格少认一种，`n=5 3` 就会变成一个实参、第二个槽静默留空。
    #[test]
    fn entry_args_text_splits_on_spaces_and_commas() {
        assert_eq!(entry_args_from_text("n=5 3"), ["n=5", "3"]);
        assert_eq!(entry_args_from_text("n=5,3"), ["n=5", "3"]);
        assert_eq!(entry_args_from_text(" n=5 ,, 3 \t\n"), ["n=5", "3"], "空段与首尾空白不产生实参");
        assert!(entry_args_from_text("").is_empty(), "空串 = 没有实参，与终端不带 --arg 同形");
        // 只切第一个 `=`：值里带 `=` 的写法与 CLI 同口径。
        assert_eq!(entry_args_from_text("n=a=b"), ["n=a=b"]);
    }

    #[test]
    fn rust_code_extraction_and_mapped_structuring() {
        assert_eq!(rust_code_of("error[E0308]: mismatched types").as_deref(), Some("E0308"));
        assert_eq!(rust_code_of("error: aborting due to 1 previous error"), None);
        assert_eq!(rust_code_of("note: [not a code]"), None);
        let line = format!(
            "{}: rustc 编译错误（映射自 DSL 位置 cell fact @ 3:1）: error[E0308]: mismatched types；生成位置: f.rs:9:1",
            errmap::CODE_MAPPED
        );
        let entries = mapped_entries(&format!("{line}\n无关行\n"));
        assert_eq!(entries.len(), 1);
        let text = Json::Arr(entries).to_pretty();
        assert!(text.contains("\"E0308\""), "{text}");
        assert!(text.contains("mismatched types"), "{text}");
    }

    #[test]
    fn save_target_allows_cwd_rscel_and_rejects_every_escape() {
        let dir = tempdir("save");
        let session = session_in(dir.clone());
        let ok = save_target("hello.rscel", &session).expect("工作目录下的 .rscel 必须允许");
        assert_eq!(ok, dir.join("hello.rscel"));

        for bad in [
            "../evil.rscel",
            "sub/../evil.rscel",
            "..\\evil.rscel",
            "notes.txt",
            "a.rscel.bak",
            "no-suffix",
            "x\0.rscel",
            "UPPER.RSCeL", // 大小写不敏感 → 允许，所以不放这里
        ] {
            let r = save_target(bad, &session);
            if bad == "UPPER.RSCeL" {
                assert!(r.is_ok(), "{bad} 应当被允许（后缀大小写不敏感）");
            } else {
                assert!(r.is_err(), "必须拒绝 {bad}");
            }
        }
        // 绝对路径越界
        assert!(save_target(dir.join("..").join("outside.rscel").to_str().unwrap(), &session).is_err());
        // 空文件名且没有 --file
        assert!(save_target("", &session).is_err());
        // 子目录（工作目录**直接**下面之外一律拒绝）
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        assert!(save_target("sub/x.rscel", &session).is_err(), "子目录不在白名单里");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_target_allows_only_the_file_named_on_the_command_line() {
        let dir = tempdir("save2");
        let named = dir.join("named.rscel");
        std::fs::write(&named, "x").unwrap();
        let mut session = session_in(dir.join("workdir"));
        std::fs::create_dir_all(&session.workdir).unwrap();
        session.file = Some(named.clone());
        assert_eq!(save_target("", &session).unwrap(), named);
        assert_eq!(save_target(named.to_str().unwrap(), &session).unwrap(), named);
        assert!(save_target(dir.join("other.rscel").to_str().unwrap(), &session).is_err(), "别的绝对路径必须拒");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn needs_async_only_when_await_appears_in_passthrough() {
        let plain = parse_program(LEGAL, 0).program;
        assert!(!needs_async(&plain, "main"));
        assert!(!needs_async(&plain, "nope"));
        let held = parse_program("cell main;\nreceive();\nlet x = f().await;\ndie;\n", 0).program;
        assert!(needs_async(&held, "main"));
        // 块内的 await 同样算（§3.5.2 的嵌套透传）。
        let nested = parse_program("cell main;\nreceive();\nif a { let x = f().await; }\ndie;\n", 0).program;
        assert!(needs_async(&nested, "main"));
    }

    #[test]
    fn report_text_and_mermaid_are_both_produced_from_topology_only() {
        let p = parse_program(LEGAL, 0).program;
        let diags = check_program(&p).diagnostics;
        let text = report(&p, "t.rscel", &diags, false);
        assert!(text.contains("入口: main"), "{text}");
        assert!(text.contains("风险点:"), "{text}");
        let m = report(&p, "t.rscel", &diags, true);
        assert!(m.starts_with("graph TD"), "{m}");
        assert!(m.contains("-->"), "{m}");
    }

    /// docs/05 P2-⑤：`rscel graph` stdout 的「风险点」那一行必须是**同一份** check 诊断
    /// 经唯一渲染器出来的文本 —— 逐字比较（位数由 `diag_print` 的 `{:03}` 一处决定，
    /// 形状本身另有 `cli_smoke::terminal_diagnostic_codes_are_padded_and_searchable` 钉住）。
    ///
    /// 改前那一行是 `api::report` 里手抄的 `format!("RSC-W{:03}: {message}；位置: {cell}")`，
    /// 与 `rscel check` 的输出有三处实测差（本机、同一份样例、同一个二进制）：
    /// `RSC-W004` vs `RSC-W4`、**整条 `detail` 不见**（「目标可接收的键：["x"]」这类可操作的
    /// 半句）、`位置: main` vs `位置: cell main @ 7:20`（没有行列）。这三条各钉一次。
    #[test]
    fn risk_point_lines_are_verbatim_the_check_renderer() {
        let src = "cell main;\nreceive(x: i64);\nlet cfg: i64 = 1i64;\nlet items: Vec<i64> = vec![1i64];\n\
                   jump and w go with(cfg -> bogus) over items;\nexit go with();\n\
                   cell w;\nreceive(y: i64);\nexit go with();\n";
        let p = parse_program(src, 0).program;
        let diags = check_program(&p).diagnostics;
        let rendered = crate::diag_print::format_diags("t.rscel", &diags);
        let text = report(&p, "t.rscel", &diags, false);
        // 风险点那一节：每条缩进两空格，去掉缩进就应当与 check 的行逐字相等。
        let risk: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("  RSC-"))
            .map(|l| l.trim_start_matches("  "))
            .collect();
        let want: Vec<&str> = rendered.iter().map(String::as_str).collect();
        assert_eq!(risk, want, "风险点那一行必须与 check 的渲染逐字相同");
        assert!(!want.is_empty(), "样例必须至少发出一条告警，否则上面三条断言都是空的");
        // 细节与行列都在（缺任意一条 = 又回到手抄那一套）。
        let line = &want[0];
        assert!(line.contains("目标可接收的键"), "detail 被丢了: {line}");
        assert!(line.contains("位置: cell main @ "), "行列被丢了: {line}");
    }

    #[test]
    fn initial_json_gives_file_and_source() {
        let dir = tempdir("init");
        let mut session = session_in(dir.clone());
        session.source = "cell main;\nreceive();\ndie;\n".to_string();
        let text = initial_json(&session).to_pretty();
        assert!(text.contains("\"file\": null"), "{text}");
        assert!(text.contains("cell main"), "{text}");
        session.file = Some(dir.join("x.rscel"));
        assert!(initial_json(&session).to_pretty().contains("x.rscel"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn artifact_text_requires_a_completed_build() {
        let dir = tempdir("art");
        let session = session_in(dir.clone());
        assert_eq!(artifact_text(&session, "rs"), None, "没构建过就没有产物");
        {
            let mut art = session.artifacts();
            art.built = true;
            art.rs = Some("fn main() {}".to_string());
            art.stdout = "120\n".to_string();
        }
        assert_eq!(artifact_text(&session, "rs").as_deref(), Some("fn main() {}"));
        assert_eq!(artifact_text(&session, "stdout").as_deref(), Some("120\n"));
        assert!(artifact_text(&session, "bogus").unwrap().contains("未知的 kind"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -------------------------------------------------- P1-14 运行期那一步并进 exit
    //
    // 这一族测的是映射本身，不是端到端 —— 端到端只能造出「产物自己退了非 0」那一档
    // （真编译 + 真 panic，钉在 `crates/rscel-cli/tests/editor_test.rs`），而「系统拒绝启动
    // 产物」与「读不到退出码」两档**没法从外部确定性造出来**：rustc 成功 ⇒ 那个位置上是真镜像，
    // rustc 失败 ⇒ 根本走不到运行步。所以 `spawn` 留了注入点，两臂在这里各钉一条；
    // 同一根 `merge_run_exit` 调用由端到端那条覆盖，注入点换的只是进程怎么起。

    fn run_of(code: Option<i32>, stdout: &str, stderr: &str) -> ProductRun {
        ProductRun {
            code,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
        }
    }

    #[test]
    fn a_product_that_exits_nonzero_hands_its_own_code_to_exit() {
        // 101 = 生成物里 panic! 的 Rust 约定码，逐字透传（口径 (a) 那一档）。
        let mut buf = String::new();
        let mut out = String::new();
        let exit = merge_run_exit(0, Path::new("d:/t/edit-last.exe"), &mut buf, &mut out, |_| {
            Ok(run_of(Some(101), "", "thread 'main' panicked at boom"))
        });
        assert_eq!(exit, 101, "运行期非 0 必须回写 exit，改前这里是 0");
        assert!(
            buf.contains("\n产物退出码 Some(101)"),
            "退出码那行文本要逐字留着，它是'哪一步失败'的唯一分开的依据：{buf:?}"
        );
        assert!(buf.contains("// 产物运行期 stderr"), "panic 文本要进 stderr: {buf:?}");
        assert!(buf.contains("boom"), "panic 正文不许被裁掉：{buf:?}");
        assert_eq!(out, "", "非 0 那一档 stdout 就是空的（前端于是显示空输出页签 + 红 pill）");
    }

    #[test]
    fn a_product_the_system_refuses_to_start_is_the_io_arm() {
        // ①那一格：os error 2（改前 P2-⑩ 的改前日志里逐字见过这一形状，配的是 "exit": 0）。
        let mut buf = String::new();
        let mut out = String::new();
        let exit = merge_run_exit(0, Path::new("d:/t/edit-last.exe"), &mut buf, &mut out, |_| {
            Err(std::io::Error::from_raw_os_error(2))
        });
        assert_eq!(exit, RUN_NOT_DELIVERED_EXIT, "跑不起来该归 IO 错误那一档 3");
        // P1-17 之后这一串走 [`path_text`] ⇒ 夹具那一份 `d:/t/…` 印出来在 Windows 上是反斜杠。
        // 断言写成"两套形状各判一次"而不是套用 `path_text(...)`：那会把判据退化成与实现同义反复。
        let named = if cfg!(windows) { r"RSC: 运行产物 d:\t\edit-last.exe 失败" } else { "RSC: 运行产物 d:/t/edit-last.exe 失败" };
        assert!(buf.contains(named), "要点名是哪个产物（且只印一套分隔符）：{buf:?}");
        assert!(buf.contains("按 IO 错误那一档交 3"), "映射本身要写在诊断里：{buf:?}");
        assert_eq!(out, String::new());
    }

    #[test]
    fn a_product_that_leaves_no_exit_code_is_the_same_io_arm() {
        // `code()` 为 None = 进程结束了但读不到码（POSIX 上被信号终止那一类），同一档。
        let mut buf = String::new();
        let mut out = String::new();
        let exit = merge_run_exit(0, Path::new("d:/t/edit-last.exe"), &mut buf, &mut out, |_| {
            Ok(run_of(None, "半份输出", ""))
        });
        assert_eq!(exit, RUN_NOT_DELIVERED_EXIT, "读不到码不等于成功");
        assert!(buf.contains("产物退出码 None"), "{buf:?}");
        assert_eq!(out, "半份输出", "已经收到的 stdout 仍然照给前端，不因为这档失败就丢");
    }

    #[test]
    fn a_compile_failure_is_kept_and_the_product_is_never_started() {
        // 反向那一格：改前 `exit` 只来自编译那一步，改后也必须**只有**运行期才有权改它。
        // 2 是 rustc 的码（`docs/07` §8），被产物那边的数盖掉就成了假诊断。
        let mut buf = String::new();
        let mut out = String::new();
        let mut spawned = false;
        let exit = merge_run_exit(2, Path::new("d:/t/edit-last.exe"), &mut buf, &mut out, |_| {
            spawned = true;
            Ok(run_of(Some(101), "", ""))
        });
        assert_eq!(exit, 2, "编译阶段的码逐字保留");
        assert!(!spawned, "编译失败时一个字节都不许运行产物（改前那个 if exit == 0 的闸门要在）");
        assert!(buf.is_empty(), "{buf:?}");
        assert_eq!(out, "");
    }

    #[test]
    fn a_clean_run_still_reports_zero_and_keeps_the_streams_apart() {
        // 成功臂（含 debug 埋点走 stderr 这一形状）：这一条是"改后没有把好结果判成失败"的反面闸门。
        let mut buf = String::new();
        let mut out = String::new();
        let exit = merge_run_exit(0, Path::new("d:/t/edit-last.exe"), &mut buf, &mut out, |_| {
            Ok(run_of(Some(0), "total= 12\n", "[rsc] cell main exit"))
        });
        assert_eq!(exit, 0);
        assert_eq!(out, "total= 12\n", "stdout 字段仍只放产物自己的输出");
        assert!(buf.contains("[rsc] cell main exit"), "埋点仍走 stderr 那一节：{buf:?}");
        assert!(!buf.contains("产物退出码"), "成功时不许出现失败说明：{buf:?}");
    }
}
