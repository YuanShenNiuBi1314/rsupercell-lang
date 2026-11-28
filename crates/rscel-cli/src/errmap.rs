//! rustc 错误反映射（§15.2）。
//!
//! 流水线位置：`rscel build` → `rustc --error-format=json` 捕获 stderr → 本模块把
//! 每条诊断的 `spans[].line_start` 拿去查 §12.9 的 `.map.json` → 渲染成 DSL 作者看得懂的
//! `RSC-E900` / `RSC-E901` / 未映射说明，写 stderr。
//!
//! ## 为什么用 `--error-format=json` 而不是 `--message-format=json`
//!
//! 交接文档 §7 原先记的是「rustc 不支持 `--message-format` flag」——**结论对，归因错**：
//! `--message-format` 是 **cargo** 的 flag，rustc 对应的是 `--error-format`。
//! 实测（rustc 1.97.1，本机）：
//! ```text
//! rustc --message-format=json a.rs  → error: Unrecognized option: 'message-format'（退出 1）
//! rustc --error-format=json   a.rs  → stderr 变成每行一个 JSON 对象（NDJSON）
//! ```
//! 所以规格 §15.2 写的 `--message-format=json` 在 rustc 上落地为 `--error-format=json`。
//!
//! ## 为什么输出渲染是纯函数
//!
//! 项目规约要求测试能断言诊断文本。`eprintln!` 打到真实 stderr，集成测试拿不到；
//! [`render_diagnostics`] 返回 `String`，CLI 层只负责打印它，测试直接喂真实 rustc
//! 产出的 NDJSON（或手工构造的样本）断言文本 —— 也顺带保证「退出码 2」这条路径
//! 不需要依赖 workspace 里不稳定的二进制路径。
//!
//! ## 为什么还要补一句「DSL 语义」
//!
//! 反映射能把 rustc 的错误**定位**打回 DSL（`cell main @ 13:1`），但有些失败的原因
//! 根本是转译器的形状要求，rustc 只会用 Rust 的话说一遍：
//! `jump and … over …` 给集合的每个元素派生一个实例，被接收的实参因此**每实例各要一份**
//! （生成物在 `rscel_gen::codegen::emit_group_spawn` 那一处发 `__rsc_extra_k.clone()`），实参类型不是
//! `Clone` 时就撞 `error[E0599]: no method named 'clone' found …`。用户从这条消息里
//! 看不出「DSL 为什么需要复制」，也看不出该改成什么 —— 这正是 `docs/05` P1-3 登记的第二半。
//!
//! 这一层**不做类型猜测**（check 层零依赖、只看得见类型文本，判不了 `Clone`）：
//! 它只在 rustc **已经**因为这件事失败时，把生成器**确实**逐实例复制了哪几个键
//! （[`rscel_gen::codegen::per_instance_args`]，与发 `.clone()` 的那段代码同源）
//! 和 §10.5 的改法说出来。零误报面：程序没编译失败时这条解释一行都不出。
//!
//! ## 为什么还要读 `spans[].expanded`（宏展开的边界，2026-10-12 实测）
//!
//! 反映射拿的是 `spans[].line_start`。代码一旦经过宏展开，rustc 的主 span 指的就是
//! **宏定义体里那一行**而不是调用点，本机 rustc 1.97.1 实测三种形状：
//!
//! | 形状 | 主 span 落在 | 展开链给的调用点 |
//! | --- | --- | --- |
//! | Cell 体内 `println!("..")` 类型不符 | `library/std/src/macros.rs:145:23`（**别的文件**） | 生成文件 299:24 ⇒ DSL `3:1` |
//! | 顶层自定义 `macro_rules!`（§3.5.4 的隐含 extern），错在**宏体里**的字面量 | 同一份生成文件的**宏定义行 299** | 生成文件 306:5 = Cell 里 `extern rust { boom!(); }` 那一行（**同样在 extern 区间**） |
//! | 同一个自定义宏，错的是**传进去的实参** | 调用点行 | 调用点行 |
//!
//! 第二行的主 span 自己就查得到表（宏定义行属于那条 extern 区间）⇒ RSC-E901，与改动前**逐字相同**；
//! 链上那一层也落在 extern 区间，追与不追结论都是 E901，所以实现**只在主 span 查不到表时才追链**
//! （少一处改动就少一处回归面）。第三行本来就读得对。
//! **只有第一行今天是错的**：文件名不是生成文件 ⇒ 走「未映射」分支，而那句措辞
//! 写着「位于编译器自身生成区间：内嵌运行时 / 生成器补的控制流，无 DSL 对应位置」——
//! 它既不是我们的运行时，也不是「无对应位置」（调用点 DSL 行就在 `expanded` 里躺着）。
//! 所以这一层做两件事：① 主 span 查不到表时，沿展开链**由外向内**找第一个落进
//! 本生成文件且有 DSL 位置的调用点，按它反映射，并把「位置来自宏调用点」写进措辞
//! （不写的话用户会看见一个与 rustc 报的行号不一致的 DSL 行，以为映射错了）；
//! ② 实在找不到时，措辞按文件名分档说清是「自身生成区间」还是「不在本生成文件里」，
//! 不许再把 std 的宏定义说成我们自己的运行时。
//! 跨文件那一半的护栏不变：任何一级都要 `file_name` 认得出是本次生成的那份文件才敢映射。

use std::collections::HashMap;

use rscel_gen::srcmap::{parse_json, Json, MapEntry, SrcMap};

/// §15.2：rustc 错误落在 DSL 语句区间内（非 extern）时的错误码。
pub const CODE_MAPPED: &str = "RSC-E900";
/// §15.2：rustc 错误落在 `extern rust {}` 区间内（不做反映射）时的错误码。
pub const CODE_IN_EXTERN: &str = "RSC-E901";
/// 无源码位置的 rustc 汇总行（`aborting due to …`、linker 失败之类）的渲染前缀。
///
/// 做成常量而不是在 [`render_one`] 里写一遍字面串：[`linker_could_not_open_target`] 判的
/// **就是这一行的形状**，两处各抄一份的话，改措辞的那一批会让判定静默失效
/// —— 本仓库为「同一个规则两处各抄一份」记过账（`docs/02` §15.2 末）。
pub const SUMMARY_PREFIX: &str = "rustc（编译器汇总信息，无源码位置）: ";

/// 一条 rustc 诊断（只取反映射需要的字段，其余字段丢弃是**有意**的：
/// `children` 里的建议片段、`note` 之类不影响定位，全量转发会把用户淹死）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RustcDiag {
    /// `message`（rustc 的一句话诊断）。
    pub message: String,
    /// `code.code`，如 `E0308`；lint 类诊断没有 code。
    pub code: Option<String>,
    /// `level`：`error` / `warning` / `note` / `failure-note` / `help`。
    pub level: String,
    /// 主 span 的文件名；无 span 时为空。
    pub file: String,
    /// 主 span 的起始行（1 起始）；无 span 时为 0。
    pub line: usize,
    /// 主 span 的起始列（1 起始，按字符）；无 span 时为 0。
    pub col: usize,
    /// 是否带可用位置（`line == 0` 的汇总信息如 "aborting due to ..." 为 false）。
    pub has_span: bool,
    /// 主 span 的宏展开链，**由内向外**排（第 0 个是直接产出错误 span 的那个宏）。
    /// 空 = 这条诊断不在任何宏展开里。见模块文档的「为什么要读 `spans[].expanded`」。
    pub expansions: Vec<ExpansionSite>,
}

/// 宏展开链上的一级：rustc JSON 的 `spans[].expanded` 节点。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpansionSite {
    /// `macro_decl_name`，如 `println!`；rustc 没给时为空。
    pub macro_name: String,
    /// 这一级调用点的 `file_name`（宏在别处定义时，调用点仍然在本次生成的文件里）。
    pub file: String,
    /// 调用点起始行；缺失时为 0。
    pub line: usize,
    /// 调用点起始列。
    pub col: usize,
}

impl RustcDiag {
    /// `error[E0308]: mismatched types` 形式的一行摘要。
    pub fn summary(&self) -> String {
        let level = self.level_word();
        match &self.code {
            Some(c) => format!("{level}[{c}]: {}", self.message),
            None => format!("{level}: {}", self.message),
        }
    }

    fn level_word(&self) -> &str {
        match self.level.as_str() {
            "error" => "error",
            "warning" => "warning",
            "note" => "note",
            "failure-note" => "note",
            "help" => "help",
            other => other,
        }
    }

    /// 是否 error 级（决定 `build` 的成败；CLI 只用 rustc 退出码判成败，
    /// 这个判定用于「成功但带 warning」时过滤掉 note/help 之类噪声的补充说明）。
    pub fn is_warning(&self) -> bool {
        self.level == "warning"
    }
}

/// 解析 NDJSON 的一行。
///
/// 返回 `None` 表示「这行不是 rustc 的诊断 JSON」（空行、或 rustc 启动失败时的
/// 纯文本 `error: Unrecognized option: ...`）—— 调用方必须把它**原样输出**，
/// 绝不静默丢弃（§15.2 第 4 条：多个诊断全部输出）。
pub fn parse_diagnostic(line: &str) -> Option<RustcDiag> {
    let t = line.trim();
    if t.is_empty() || !t.starts_with('{') {
        return None;
    }
    let root = parse_json(t).ok()?;
    // rustc 的 NDJSON 每行都带 `"$message_type": "diagnostic"`。
    // **不**用它做过滤门槛：未来 rustc 若新增其它类型（或旧版本没这个字段），
    // 拿它当筛子就等于把真诊断丢了（§15.2 第 4 条要求全部输出）。
    let message = root.get("message").and_then(Json::as_str).unwrap_or("").to_string();
    let code = root
        .get("code")
        .and_then(|c| c.get("code"))
        .and_then(Json::as_str)
        .map(|s| s.to_string());
    let level = root.get("level").and_then(Json::as_str).unwrap_or("error").to_string();

    // 主 span 优先（`is_primary: true`），没有 primary 就取第一个 span —— §15.2 第 2 条。
    // 展开链只跟**被选中的那一条** span 走：其余 span 是次级标注（"expected due to this"
    // 之类），追它们的链会把定位指到别的语句上去。
    let mut chosen: Option<(String, usize, usize, Vec<ExpansionSite>)> = None;
    if let Some(Json::Arr(spans)) = root.get("spans") {
        for sp in spans {
            let file = sp.get("file_name").and_then(Json::as_str).unwrap_or("").to_string();
            let line_no = sp.get("line_start").and_then(Json::as_usize).unwrap_or(0);
            let col = sp.get("column_start").and_then(Json::as_usize).unwrap_or(0);
            let primary = sp.get("is_primary").and_then(Json::as_bool).unwrap_or(false);
            if primary {
                chosen = Some((file, line_no, col, expansion_chain(sp)));
                break;
            }
            if chosen.is_none() && line_no != 0 {
                chosen = Some((file, line_no, col, expansion_chain(sp)));
            }
        }
    }
    let (file, line_no, col, expansions) = chosen.unwrap_or_default();
    let has_span = line_no != 0;
    Some(RustcDiag { message, code, level, file, line: line_no, col, has_span, expansions })
}

/// 取一条 span 的宏展开链（`expansion` → `span` → `expansion` …），由内向外。
///
/// 不设层数上限：`parse_json` 产出的是**有限的树**，每一级都往下走一层子节点，
/// 所以循环必然终止；再加一道计数器只会把「宏嵌套真的超过 N 层」这个事实吃掉。
fn expansion_chain(span: &Json) -> Vec<ExpansionSite> {
    let mut out = Vec::new();
    let mut node = span.get("expansion");
    while let Some(exp) = node {
        let Some(site) = exp.get("span") else { break };
        out.push(ExpansionSite {
            macro_name: exp
                .get("macro_decl_name")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
            file: site.get("file_name").and_then(Json::as_str).unwrap_or("").to_string(),
            line: site.get("line_start").and_then(Json::as_usize).unwrap_or(0),
            col: site.get("column_start").and_then(Json::as_usize).unwrap_or(0),
        });
        node = site.get("expansion");
    }
    out
}

/// 一条 jump 语句在**生成物形状**上留下的两条事实，供反映射补「DSL 语义」那一句。
///
/// 索引键是 `(cell 名, DSL 行, DSL 列)` —— 与 `.map.json` 里 `dsl.cell` / `dsl.line` /
/// `dsl.col` 同源（那一处由 `srcmap::span_of_stmt` 取语句 span，本表取 `JumpStmt::span`，
/// 同一个值），所以命中映射条目就等于命中这条 jump。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpHints {
    inner: HashMap<(String, u32, u32), JumpHint>,
}

/// [`JumpHints`] 里的一条。两个字段都可能为空（空集就不该出现在表里）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpHint {
    /// 没有任何目标 receive 键接收的实参键（rustc E0061 那一族的根因）。
    pub unconsumed: Vec<String>,
    /// 每个派生实例各要一份、因此要求 `Clone`/`Copy` 的实参键（E0599 / E0277 那一族）。
    pub clone_required: Vec<String>,
}

impl JumpHints {
    /// 空表：不需要补语义说明的调用路径（如只渲染 warning）用它。
    pub fn empty() -> Self {
        Self::default()
    }

    fn insert(&mut self, key: (String, u32, u32), f: impl FnOnce(&mut JumpHint)) {
        f(self.inner.entry(key).or_default());
    }

    fn get(&self, cell: &str, line: u32, col: u32) -> Option<&JumpHint> {
        self.inner.get(&(cell.to_string(), line, col))
    }
}

/// 扫一遍程序，建出 [`JumpHints`]。
///
/// **为什么不自己判「要不要 clone」**：那是生成器的事，判定住在
/// [`rscel_gen::codegen::per_instance_args`]（它按 `over` + 单目标 + 键在 receive 里
/// 这三条给出会被逐实例复制的键）。多余实参那一半同理复用
/// [`rscel_check::contracts::unconsumed_and_args`]，与契约期 RSC-W004 同一个口径 ——
/// 两处各抄一份必然漂移，这在 `docs/02` §15.2 末尾已经记过账。
pub fn build_jump_hints(program: &rscel_parser::Program) -> JumpHints {
    let mut hints = JumpHints::default();
    for site in rscel_gen::codegen::per_instance_args(program) {
        hints.insert((site.cell, site.line, site.col), |h| h.clone_required = site.keys);
    }
    for cell in program.cells() {
        for stmt in &cell.body {
            let rscel_parser::Stmt::Jump(j) = stmt else { continue };
            if j.kind != rscel_parser::JumpKind::And {
                continue;
            }
            let unconsumed = rscel_check::contracts::unconsumed_and_args(program, j);
            if !unconsumed.is_empty() {
                hints.insert((cell.name.clone(), j.span.line, j.span.col), |h| h.unconsumed = unconsumed);
            }
        }
    }
    hints
}

/// rustc 的失败是不是「这个实参得能复制」这一件事。
///
/// 只认两种报法：`E0599`（找不到 `clone` 方法）与 `E0277`（trait bound 不满足），
/// 并且**消息里真的在说 clone/Clone** —— 不满足就不补话，绝不把别的错误解释成这一条。
fn is_clone_shortfall(diag: &RustcDiag) -> bool {
    match diag.code.as_deref() {
        Some("E0599") => diag.message.contains("clone"),
        Some("E0277") => diag.message.contains("Clone"),
        _ => false,
    }
}

/// 该给这条诊断补的「DSL 语义」那一句；不需要补时 `None`。
///
/// 追加在**同一行**而不是另起一行：`api.rs::mapped_entries` 按 `码: 剩余文本` 切三段
/// 给编辑器前端，多一行会让它变成一条没有码的孤儿文本。
fn jump_hint_text(diag: &RustcDiag, entry: &MapEntry, hints: &JumpHints) -> Option<String> {
    let hint = hints.get(&entry.dsl.cell, entry.dsl.line, entry.dsl.col)?;
    if is_clone_shortfall(diag) && !hint.clone_required.is_empty() {
        return Some(format!(
            "；DSL 语义: §10.5 这条 `jump and` 为 over 集合的每个元素各派生一个实例，\
             实参键 {:?} 每实例各要一份 ⇒ 其类型必须实现 Clone/Copy。\
             一次性持有的值请改写成 `read with(键)` 并把接收端该键注解为 Arc<T>\
             （§8.1：Arc 的 clone 只加引用计数）",
            hint.clone_required
        ));
    }
    if diag.code.as_deref() == Some("E0061") && !hint.unconsumed.is_empty() {
        return Some(format!(
            "；DSL 语义: 实参键 {:?} 没有任何目标 Cell 的 receive 键接收它\
             （契约期的多余实参告警 W004 同因），生成物只按目标的 receive 键装配实参 \
             ⇒ 删掉这些实参，或给目标 Cell 的 receive 加上同名键",
            hint.unconsumed
        ));
    }
    None
}

/// 诊断报的文件名是否就是映射表描述的那份生成文件（§15.2 前提 2）。
///
/// 这一条同时管两处：`lookup_entry` 的门槛，和「未映射」措辞的分档。各写一份必然漂移，
/// 而漂移到「门槛松、措辞紧」那一侧就会把别的文件的行号说成我们自己的运行时。
fn file_is_generated(diag_file: &str, map: &SrcMap) -> bool {
    !map.file.is_empty() && diag_file.ends_with(map.file.as_str())
}

/// 用映射表把诊断定位换回 DSL 位置。
///
/// 三个前提缺一不可，否则视为「查不到映射」：
/// 1. 诊断带行号（汇总类信息没有 span）；
/// 2. `file_name` 以映射表的 `file` 结尾 —— 防止 `include!` / 宏展开带来的**别的文件**
///    的行号被误当成我们生成文件的行号（那种行号一定在表里，会指到完全无关的语句）；
/// 3. 行号命中某条区间，且该区间有可用的 DSL 位置（`line != 0`）。
pub fn lookup_entry<'a>(diag: &RustcDiag, map: &'a SrcMap) -> Option<&'a MapEntry> {
    if !diag.has_span {
        return None;
    }
    if !file_is_generated(&diag.file, map) {
        return None;
    }
    let entry = map.lookup(diag.line)?;
    if entry.dsl.has_position() {
        Some(entry)
    } else {
        None
    }
}

/// 主 span 查不到表时的第二条路：沿宏展开链找**调用点**。
///
/// 由外向内取第一个「文件名认得出是本次生成文件、且行号命中有 DSL 位置的区间」的调用点：
/// 最外那一层才是 DSL 作者真写下的那个宏调用（往里是宏体内部的嵌套调用，
/// 那些行即便在我们的文件里也是宏定义体，不是他此刻想看的位置）。
/// 每一级都重新做文件名核对（不是只看 `diag.file`）—— 主 span 在 `library/std/src/macros.rs`
/// 而调用点在本次生成文件里，正是本函数要救的那种形状。
pub fn lookup_expansion<'a>(diag: &'a RustcDiag, map: &'a SrcMap) -> Option<(&'a ExpansionSite, &'a MapEntry)> {
    for site in diag.expansions.iter().rev() {
        if site.line == 0 || !file_is_generated(&site.file, map) {
            continue;
        }
        if let Some(entry) = map.lookup(site.line) {
            if entry.dsl.has_position() {
                return Some((site, entry));
            }
        }
    }
    None
}

/// 展开链上的宏名，按**调用顺序**（由外向内）用 `/` 连起来；一个名字都没有时 `None`。
///
/// 取由外向内是因为读起来就是一条调用链：`my_macro!/println!` = DSL 里写了 `my_macro!()`，
/// 它的宏体又调了 `println!`。rustc 不给 `macro_decl_name` 的那一级被滤掉（它没有宏名
/// 可说，我们不替它编）。
fn macro_chain_names(diag: &RustcDiag) -> Option<String> {
    let names: Vec<&str> = diag
        .expansions
        .iter()
        .rev()
        .map(|s| s.macro_name.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    if names.is_empty() {
        return None;
    }
    Some(names.join("/"))
}

/// 「映射回了 DSL 区间」那一支的渲染（两条命中路径共用，措辞只有一处定义）。
///
/// `expanded` 是命中的那个宏调用点；`None` = 主 span 自己就落进了表里（与宏无关），
/// 那种情况两个分支的文本必须与改动前**逐字相同**（`cli_smoke` / `api` 那些断言按它写）。
fn mapped_text(
    diag: &RustcDiag,
    entry: &MapEntry,
    dsl_file: &str,
    hints: &JumpHints,
    generated_pos: &str,
    expanded: Option<&ExpansionSite>,
) -> String {
    let chain = macro_chain_names(diag);
    if entry.in_extern {
        // extern 分支**不给** DSL 位置（§15.2：那块文本逐字来自用户），所以宏调用点只能
        // 报生成文件的行——但必须报：不报的话用户只看见一个 std 里的宏定义行，
        // 连"我哪一行调了这个宏"都无从对照。
        let tail = match (&chain, expanded) {
            (Some(names), Some(site)) => format!(
                "；宏 {names} 的调用点在生成文件 {}:{}:{}",
                site.file, site.line, site.col
            ),
            _ => String::new(),
        };
        return format!(
            "{CODE_IN_EXTERN}: extern rust 块内的 Rust 错误（不做反映射）: {}；rustc 位置: {generated_pos}{tail}",
            diag.summary()
        );
    }
    // error / warning 的措辞要分开：把 warning 说成「编译错误」是撒谎，
    // 而 §15.2 只给了 E900 一个码，所以沿用 E900、只替换名词。
    let noun = if diag.level == "error" { "rustc 编译错误" } else { "rustc 警告" };
    // 宏那半句非空时，DSL 行与 rustc 报的行**必然不一致**（一个是调用点，一个是宏体），
    // 不写清来源就会被读成"映射错了"。
    let note = match &chain {
        Some(names) if expanded.is_some() => format!("，位置取自宏 {names} 展开的调用点"),
        _ => String::new(),
    };
    let extra = jump_hint_text(diag, entry, hints).unwrap_or_default();
    format!(
        "{CODE_MAPPED}: {noun}（映射自 DSL 位置 cell {} @ {}:{}{note}）: {}；生成位置: {generated_pos}；DSL 源: {dsl_file}:{}:{}{extra}",
        entry.dsl.cell, entry.dsl.line, entry.dsl.col, diag.summary(), entry.dsl.line, entry.dsl.col
    )
}

/// 渲染一条诊断的 stderr 文本（三种归宿之一，见 §15.2 第 3 条）。
///
/// `dsl_file` 是 `.rscel` 源文件路径，只用在映射成功的行上，方便用户直接跳编辑器。
/// `hints` 见 [`build_jump_hints`]：只在「映射回了 DSL 语句」那一支上追加一句 DSL 语义，
/// extern 块与无映射区间本来就没有可对应的 DSL 语句，不补。
pub fn render_one(diag: &RustcDiag, map: &SrcMap, dsl_file: &str, hints: &JumpHints) -> String {
    let generated_pos = if diag.has_span {
        format!("{}:{}:{}", diag.file, diag.line, diag.col)
    } else {
        "（无源码位置）".to_string()
    };
    if let Some(entry) = lookup_entry(diag, map) {
        return mapped_text(diag, entry, dsl_file, hints, &generated_pos, None);
    }
    if !diag.has_span {
        // 没有 span 的是 rustc 的记账行（"aborting due to N previous errors" /
        // "try --explain E0308"）。它们不是独立错误，但也不能丢——丢了一条
        // "aborting due to" 用户就不知道总错误数，丢了指令就不知道去哪儿查文档。
        return format!("{SUMMARY_PREFIX}{}", diag.summary());
    }
    if let Some((site, entry)) = lookup_expansion(diag, map) {
        return mapped_text(diag, entry, dsl_file, hints, &generated_pos, Some(site));
    }
    let why_unmapped = if file_is_generated(&diag.file, map) {
        "位于编译器自身生成区间：内嵌运行时 / 生成器补的控制流，无 DSL 对应位置"
    } else {
        "位置不在本次生成的源文件里（stdlib / 依赖里的宏定义或其它源码），无 DSL 对应位置"
    };
    format!(
        "rustc 诊断（{why_unmapped}，故不做反映射）: {}；位置: {generated_pos}",
        diag.summary()
    )
}

/// 把整段 rustc NDJSON  stderr 渲染成给人看的诊断文本。
///
/// 逐行处理：空行跳过；解析不出 JSON 的行**原样带上**（见 [`parse_diagnostic`] 的说明）。
///
/// `hints` 原样透传给 [`render_one`]，见 [`build_jump_hints`]。
///
/// `only_warnings` 用于「rustc 退出 0 但 JSON 里有 warning」的场景（§16.1：
/// 只有非零退出才算编译失败）：此时只把 warning 打到 stderr，error/note 一律不打印
/// —— 退出 0 时不会真有 error，所以这里丢的不是诊断。
pub fn render_diagnostics(
    ndjson: &str,
    map: &SrcMap,
    dsl_file: &str,
    only_warnings: bool,
    hints: &JumpHints,
) -> String {
    let mut out = String::new();
    for line in ndjson.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match parse_diagnostic(line) {
            Some(diag) => {
                if only_warnings && !diag.is_warning() {
                    continue;
                }
                out.push_str(&render_one(&diag, map, dsl_file, hints));
                out.push('\n');
            }
            // 非 JSON 行：rustc 自身的启动期错误（如 flag 不认）走这里。
            // 保留原文，否则用户只会看到「编译失败」而没有任何线索。
            None => {
                if only_warnings {
                    continue;
                }
                out.push_str("rustc: ");
                out.push_str(line.trim_end());
                out.push('\n');
            }
        }
    }
    out
}

/// 数出**带源码位置**的 error 级诊断条数（给 stderr 的汇总行用）。
///
/// 为什么排除无 span 的那几条：`error: aborting due to 1 previous error` 本身也是
/// `level == "error"`，把它计入会得到「2 条错误」这种自相矛盾的数字
/// （只有 1 条真错误 + 1 条 rustc 的记账行）。
pub fn count_errors(ndjson: &str) -> usize {
    ndjson
        .lines()
        .filter_map(parse_diagnostic)
        .filter(|d| d.level == "error" && d.has_span)
        .count()
}

/// rustc 报「链接器打不开**输出文件**」时的那句话的开头（`docs/05` P2-⑦ 的 13 格实测表里，
/// 占住 `-o` 目标与占住同名 `.pdb` 的两族形状都落到这一行，只有末尾的错误号不同）。
const LINKER_TARGET_UNOPENABLE: &str = "error: linking with `link.exe` failed: exit code:";
/// 上面那一行里代表「输出文件被占住」的两个错误号，全部来自实测：
/// `1104` = 打不开输出文件写（`.exe` 被句柄占住）、`1201` = 打不开调试信息文件（`.pdb` 被占住）。
/// **其余链接错误号一律不算**这一族：`1120`（未解析符号）那类是真·代码错误，
/// 换个产物名重跑只会白烧一次 rustc，还会把用户的注意力从错误上引开。
const LINKER_HELD_TARGET_CODES: [&str; 2] = ["1104", "1201"];

/// 从**已渲染**的构建输出里认出「linker 没能打开输出文件」，认出时返回那个错误号。
///
/// **判的是渲染文本而不是 rustc 的 NDJSON**：调用方（`api::build_json`）手里只有 sink
/// 收来的成品文本，想读 NDJSON 就得复制整条 rustc 调用（两份会漂移的口径）。
/// 前缀用 [`SUMMARY_PREFIX`] 而不是自己抄一遍，理由见那个常量。
///
/// 三个必要条件，缺一不可：
/// ① 行以 [`SUMMARY_PREFIX`] 开头 ⇒ 这条诊断**没有源码位置**（`code` 为 null、无 span，
///    实测如此）。这一条同时挡住了误报：用户在 `extern rust` 里写
///    `compile_error!("linking with \`link.exe\` failed: exit code: 1104")` 时，那句话会
///    原样出现在 **RSC-E900/E901 行内部**（带 DSL 位置），形状不同、不会被认成链接失败。
/// ② 紧跟 [`LINKER_TARGET_UNOPENABLE`]。
/// ③ 行里剩下的部分以 [`LINKER_HELD_TARGET_CODES`] 之一开头（用 `starts_with` 而非全等：
///    rustc 将来在这行后面补内容时，退路必须继续工作，而不是静默失效）。
pub fn linker_could_not_open_target(rendered: &str) -> Option<&'static str> {
    for line in rendered.lines() {
        let Some(rest) = line.trim_end().strip_prefix(SUMMARY_PREFIX) else {
            continue;
        };
        let Some(tail) = rest.strip_prefix(LINKER_TARGET_UNOPENABLE) else {
            continue;
        };
        let code = tail.trim_start();
        if let Some(found) = LINKER_HELD_TARGET_CODES.iter().find(|c| code.starts_with(**c)) {
            return Some(*found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use rscel_gen::srcmap::{parse_srcmap_json, SrcMap};

    fn map() -> SrcMap {
        parse_srcmap_json(
            r#"{ "version": 1, "file": "app.rs", "runtime_lines": 300,
                 "cells": { "fact": { "line": 12, "col": 1 } },
                 "map": [
                   { "rs_line_start": 320, "rs_line_end": 326, "rs_col": 1, "kind": "stmt",
                     "in_extern": false, "dsl": { "cell": "fact", "stmt": 3, "line": 15, "col": 5 } },
                   { "rs_line_start": 327, "rs_line_end": 330, "rs_col": 1, "kind": "stmt",
                     "in_extern": true, "dsl": { "cell": "fact", "stmt": 4, "line": 16, "col": 1 } }
                 ] }"#,
        )
        .expect("样本 map 必须能读回")
    }

    const DIAG_MAPPED: &str = r#"{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"app.rs","byte_start":1,"byte_end":4,"line_start":322,"line_end":322,"column_start":9,"column_end":12,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null}],"children":[],"rendered":"..."}"#;
    const DIAG_EXTERN: &str = r#"{"$message_type":"diagnostic","message":"expected one `|`","code":null,"level":"error","spans":[{"file_name":"app.rs","byte_start":1,"byte_end":4,"line_start":328,"line_end":328,"column_start":3,"column_end":6,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null}],"children":[],"rendered":"..."}"#;
    const DIAG_RUNTIME: &str = r#"{"$message_type":"diagnostic","message":"no two closures, even if identical, have the same type","code":null,"level":"error","spans":[{"file_name":"app.rs","byte_start":1,"byte_end":4,"line_start":42,"line_end":42,"column_start":1,"column_end":2,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null}],"children":[],"rendered":"..."}"#;

    /// E900/E901 有**两头**：parser `diag::code` 的数字常量（§15.2 的码表登记处）与这里的
    /// 字符串常量（反映射不经过 `Diagnostic`，所以发出方只能是字符串）。
    /// 2026-10-12 契约码审计（`docs/05` P3）把它们钉成一致：数字那头经 `render` 出来的
    /// 前缀必须逐字等于字符串那头，否则改了任何一侧都会红。
    #[test]
    fn two_heads_of_e900_e901_agree() {
        use rscel_parser::diag::{code, Diagnostic};
        for (numeric, string_head) in [(code::E900, CODE_MAPPED), (code::E901, CODE_IN_EXTERN)] {
            let rendered = Diagnostic::error(numeric, "占位消息", rscel_parser::Span::new(0, 1, 1, 1))
                .render("app.rscel");
            assert!(rendered.starts_with(string_head), "{string_head} 对不上 {rendered}");
        }
        assert_ne!(CODE_MAPPED, CODE_IN_EXTERN);
    }

    #[test]
    fn mapped_diagnostic_yields_e900_with_dsl_position() {
        let text = render_diagnostics(DIAG_MAPPED, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("RSC-E900"), "{text}");
        assert!(text.contains("cell fact @ 15:5"), "{text}");
        assert!(text.contains("E0308"), "{text}");
        assert!(text.contains("app.rs:322:9"), "{text}");
    }

    #[test]
    fn extern_range_yields_e901_without_dsl_line() {
        let text = render_diagnostics(DIAG_EXTERN, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("RSC-E901"), "{text}");
        assert!(!text.contains("@ 16:1"), "extern 块不该做 DSL 行映射: {text}");
    }

    #[test]
    fn unmapped_range_is_not_dropped() {
        let text = render_diagnostics(DIAG_RUNTIME, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("编译器自身生成区间"), "{text}");
        assert!(text.contains("app.rs:42:1"), "{text}");
    }

    #[test]
    fn foreign_file_line_is_not_mapped() {
        // 行号在表里，但文件名不是我们的生成文件（include!/宏展开）→ 绝不反映射。
        let line = DIAG_MAPPED.replace("\"app.rs\"", "\"other.rs\"");
        let text = render_diagnostics(&line, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("位置不在本次生成的源文件里"), "{text}");
        assert!(
            !text.contains("内嵌运行时"),
            "别人的文件不能说成我们自己的运行时: {text}"
        );
        assert!(!text.contains("RSC-E900"), "{text}");
    }

    /// 模块文档表里的第一行：`println!` 里的类型不符，主 span 在 std 的宏定义体，
    /// 而调用点（我们的文件、表里有 DSL 位置）就在 `expansion.span` 里 —— 必须用它。
    #[test]
    fn macro_error_is_mapped_from_the_expansion_call_site() {
        let s = r#"{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"C:/rust/library/std/src/macros.rs","byte_start":1,"byte_end":4,"line_start":145,"line_end":145,"column_start":23,"column_end":24,"is_primary":true,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":{"span":{"file_name":"app.rs","byte_start":5,"byte_end":6,"line_start":322,"line_end":322,"column_start":9,"column_end":12,"is_primary":false,"text":[],"label":null,"suggested_replacement":null,"suggestion_applicability":null,"expansion":null},"macro_decl_name":"println!","def_site_span":{"file_name":"C:/rust/library/std/src/macros.rs","line_start":141,"column_start":1,"is_primary":false,"text":[]}}}],"children":[],"rendered":"..."}"#;
        let text = render_diagnostics(s, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("RSC-E900"), "应经展开链映射回 DSL: {text}");
        assert!(text.contains("cell fact @ 15:5"), "{text}");
        assert!(
            text.contains("位置取自宏 println! 展开的调用点"),
            "必须说明位置来源，否则用户看见的 DSL 行与 rustc 报的行不一致: {text}"
        );
        // rustc 原始位置一个字都不能丢：修的是 DSL 定位，不是替 rustc 撒谎。
        assert!(text.contains("C:/rust/library/std/src/macros.rs:145:23"), "{text}");
        assert!(!text.contains("编译器自身生成区间"), "{text}");
    }

    /// 多级展开：`my_macro!()` 的宏体里调了 `println!`。取**最外**那一层的调用点
    /// （DSL 作者写下的那条语句），但宏名按调用顺序全列出来。
    #[test]
    fn nested_macro_chain_prefers_the_outermost_dsl_call_site() {
        let s = r#"{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"C:/rust/library/std/src/macros.rs","line_start":145,"column_start":23,"is_primary":true,"expansion":{"span":{"file_name":"app.rs","line_start":328,"column_start":3,"is_primary":false,"expansion":{"span":{"file_name":"app.rs","line_start":322,"column_start":9,"is_primary":false,"expansion":null},"macro_decl_name":"my_macro!"}},"macro_decl_name":"println!"}}],"children":[]}"#;
        let text = render_diagnostics(s, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("cell fact @ 15:5"), "该取最外层的调用点（322 → DSL 15:5）: {text}");
        assert!(!text.contains("@ 16:1"), "不该停在宏体那一层（328 是 extern 区间）: {text}");
        assert!(text.contains("宏 my_macro!/println! 展开的调用点"), "{text}");
    }

    /// 展开链帮不上忙的时候（调用点也在别人的文件里 / 行号落进无 DSL 位置的区间）：
    /// 只能老实说「无 DSL 对应位置」，绝不把链上的行号硬凑成一个位置。
    #[test]
    fn unusable_expansion_chain_invents_nothing() {
        // ① 调用点在别的文件（例如 include! 进来的那份）。
        let foreign = r#"{"message":"x","level":"error","spans":[{"file_name":"C:/rust/macros.rs","line_start":145,"column_start":1,"is_primary":true,"expansion":{"span":{"file_name":"included.rs","line_start":322,"column_start":1,"is_primary":false,"expansion":null},"macro_decl_name":"m!"}}],"children":[]}"#;
        let text = render_diagnostics(foreign, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("位置不在本次生成的源文件里"), "{text}");
        assert!(!text.contains("RSC-E900"), "{text}");
        // ② 调用点在我们的文件里，但那一行是编译器自身生成区间（没有 DSL 位置）。
        let runtime = r#"{"message":"x","level":"error","spans":[{"file_name":"app.rs","line_start":42,"column_start":1,"is_primary":true,"expansion":{"span":{"file_name":"app.rs","line_start":42,"column_start":1,"is_primary":false,"expansion":null},"macro_decl_name":"m!"}}],"children":[]}"#;
        let text = render_diagnostics(runtime, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("编译器自身生成区间"), "{text}");
        assert!(!text.contains("RSC-E900"), "{text}");
    }

    /// 展开链的最外层落在 `extern rust` 区间时（用户自定义宏里再调 std 宏，调用点本身
    /// 也是 Rust 文本）：仍走 RSC-E901，但要把调用点的生成文件位置补上——E901 按 §15.2
    /// 不给 DSL 位置，不补的话用户只剩一个 std 源码行，连自己哪一行调的宏都看不见。
    #[test]
    fn extern_call_site_through_a_macro_reports_the_site() {
        let s = r#"{"$message_type":"diagnostic","message":"mismatched types","code":{"code":"E0308","explanation":null},"level":"error","spans":[{"file_name":"C:/rust/library/std/src/macros.rs","line_start":145,"column_start":23,"is_primary":true,"expansion":{"span":{"file_name":"app.rs","line_start":322,"column_start":9,"is_primary":false,"expansion":{"span":{"file_name":"app.rs","line_start":328,"column_start":3,"is_primary":false,"expansion":null},"macro_decl_name":"wrap!"}},"macro_decl_name":"println!"}}],"children":[]}"#;
        let text = render_diagnostics(s, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("RSC-E901"), "最外层调用点在 extern 区间内: {text}");
        assert!(
            text.contains("宏 wrap!/println! 的调用点在生成文件 app.rs:328:3"),
            "{text}"
        );
        assert!(!text.contains("RSC-E900"), "{text}");
        assert!(!text.contains("@ 15:5"), "不该用最内层: {text}");
    }

    // ------------------------------------------------------------ P2-⑨ 链接器占用判定

    /// `docs/05` P2-⑦ 留档的**逐字**渲染行（占住 `-o` 目标是 1104，只占住同名 `.pdb` 是 1201）。
    const RENDERED_LINKER_1104: &str =
        "rustc（编译器汇总信息，无源码位置）: error: linking with `link.exe` failed: exit code: 1104";
    const RENDERED_LINKER_1201: &str =
        "rustc（编译器汇总信息，无源码位置）: error: linking with `link.exe` failed: exit code: 1201";
    /// 上面那两行的 NDJSON 原样（实测：`code` 为 null、**没有 span、没有文件名**）。
    const NDJSON_LINKER_1104: &str = r#"{"$message_type":"diagnostic","message":"linking with `link.exe` failed: exit code: 1104","code":null,"level":"error","spans":[],"children":[],"rendered":"..."}"#;
    const NDJSON_LINKER_1201: &str = r#"{"$message_type":"diagnostic","message":"linking with `link.exe` failed: exit code: 1201","code":null,"level":"error","spans":[],"children":[],"rendered":"..."}"#;

    #[test]
    fn the_two_measured_linker_lines_are_recognised() {
        assert_eq!(linker_could_not_open_target(RENDERED_LINKER_1104), Some("1104"));
        assert_eq!(linker_could_not_open_target(RENDERED_LINKER_1201), Some("1201"));
        // 真实构建输出里它不是单独一行，而是夹在汇总行中间（③d 留档那三行的形状）。
        let mixed = format!(
            "{RENDERED_LINKER_1104}\nrustc（编译器汇总信息，无源码位置）: error: aborting due to 1 previous error\n"
        );
        assert_eq!(linker_could_not_open_target(&mixed), Some("1104"));
    }

    /// **反漂移耦合测试**：判定读的是渲染文本，而渲染文本的措辞由 [`render_one`] 决定。
    /// 这条把两头接起来 —— 改了前缀措辞而忘了改判定，这里当场红，而不是让退路静默失效。
    #[test]
    fn the_renderer_output_is_what_the_predicate_reads() {
        for (ndjson, code) in [(NDJSON_LINKER_1104, "1104"), (NDJSON_LINKER_1201, "1201")] {
            let rendered = render_diagnostics(ndjson, &map(), "app.rscel", false, &JumpHints::empty());
            assert_eq!(
                linker_could_not_open_target(&rendered),
                Some(code),
                "渲染出来的文本必须能被判定认出:\n{rendered}"
            );
        }
    }

    /// 负例：**普通的编译失败绝不能被认成"输出文件被占住"**，否则一个真错误会被换成
    /// 「换个名字再试一次」，那是把用户的错误静默降级成 700ms 的白烧。
    #[test]
    fn ordinary_compile_failures_are_not_a_held_target() {
        let text = render_diagnostics(DIAG_MAPPED, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("E0308"), "样本自身要真是错误诊断:\n{text}");
        assert_eq!(linker_could_not_open_target(&text), None);
        // 无 span 但不是 linker 那一行（rustc 的记账行）。
        assert_eq!(
            linker_could_not_open_target(
                "rustc（编译器汇总信息，无源码位置）: error: aborting due to 1 previous error"
            ),
            None
        );
        // 我们自己的汇总行（非 rustc 文本）。
        assert_eq!(
            linker_could_not_open_target("rustc 编译失败 (exit Some(2)): 1 条带位置的 error 诊断"),
            None
        );
        // 完全空的输出。
        assert_eq!(linker_could_not_open_target(""), None);
    }

    /// 别的链接错误号**不属于**"输出文件被占住"这一族（1120 是未解析符号，换名重跑照样失败）。
    #[test]
    fn other_linker_exit_codes_are_not_a_held_target() {
        let s = NDJSON_LINKER_1104.replace("exit code: 1104", "exit code: 1120");
        let rendered = render_diagnostics(&s, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(rendered.contains("1120"), "{rendered}");
        assert_eq!(linker_could_not_open_target(&rendered), None);
    }

    /// 用户在 `extern rust` 里写 `compile_error!("linking with … exit code: 1104")` 时，
    /// 那句话会**带位置**出现在 RSC-E900/E901 行内部。那一行不是 rustc 的汇总行，
    /// 判据必须区分得开 —— 否则"用户代码里有这句话"就变成了"产物被占住"。
    #[test]
    fn a_user_message_quoting_the_linker_sentence_is_not_a_held_target() {
        let quoted = NDJSON_LINKER_1104.replace("\"spans\":[],", "\"spans\":[{\"file_name\":\"app.rs\",\"line_start\":322,\"line_end\":322,\"column_start\":1,\"column_end\":9,\"is_primary\":true}],");
        let d = parse_diagnostic(&quoted).expect("样本必须带 span");
        assert!(d.has_span, "样本要真带位置");
        let text = render_diagnostics(&quoted, &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("RSC-E900"), "带位置的那条应走反映射:\n{text}");
        assert_eq!(linker_could_not_open_target(&text), None);
    }

    /// 读侧本身：链的顺序（由内向外）、宏名、以及「不是宏展开时必须是空链」
    /// ——上面四条渲染测试全都依赖这个前提。
    #[test]
    fn expansion_chain_is_read_innermost_first() {
        let s = r#"{"message":"x","level":"error","spans":[{"file_name":"o.rs","line_start":1,"column_start":1,"is_primary":true,"expansion":{"span":{"file_name":"app.rs","line_start":328,"column_start":3,"is_primary":false,"expansion":{"span":{"file_name":"app.rs","line_start":322,"column_start":9,"is_primary":false,"expansion":null},"macro_decl_name":"outer!"}},"macro_decl_name":"inner!"}}]}"#;
        let d = parse_diagnostic(s).expect("应解析成功");
        assert_eq!(
            d.expansions,
            vec![
                ExpansionSite { macro_name: "inner!".to_string(), file: "app.rs".to_string(), line: 328, col: 3 },
                ExpansionSite { macro_name: "outer!".to_string(), file: "app.rs".to_string(), line: 322, col: 9 },
            ]
        );
        // `"expansion":null` 的普通诊断必须是空链（不许凭空造一句「宏展开」）。
        assert!(parse_diagnostic(DIAG_MAPPED).expect("能解析").expansions.is_empty());
    }

    #[test]
    fn non_json_line_survives() {
        let text = render_diagnostics("error: Unrecognized option: 'message-format'", &map(), "app.rscel", false, &JumpHints::empty());
        assert!(text.contains("Unrecognized option"), "{text}");
    }

    #[test]
    fn only_warnings_filters_out_notes() {
        let note = r#"{"$message_type":"diagnostic","message":"aborting due to 1 previous error","code":null,"level":"error","spans":[],"children":[],"rendered":null}"#;
        let warn = r#"{"$message_type":"diagnostic","message":"unused variable: `x`","code":null,"level":"warning","spans":[{"file_name":"app.rs","line_start":322,"column_start":9,"is_primary":true}],"children":[],"rendered":null}"#;
        let text = render_diagnostics(&format!("{note}\n{warn}"), &map(), "app.rscel", true, &JumpHints::empty());
        assert!(!text.contains("aborting"), "{text}");
        assert!(text.contains("unused variable"), "{text}");
        // 汇总行（无 span）不算一条真错误，否则「1 条错误 + aborting」会被数成 2 条。
        assert_eq!(count_errors(&format!("{note}\n{warn}")), 0);
        assert_eq!(count_errors(DIAG_MAPPED), 1);
    }

    #[test]
    fn no_primary_span_falls_back_to_first_span() {
        let s = r#"{"$message_type":"diagnostic","message":"expected","level":"error","spans":[{"file_name":"app.rs","line_start":327,"column_start":2,"is_primary":false}]}"#;
        let d = parse_diagnostic(s).expect("应解析成功");
        assert_eq!((d.line, d.col), (327, 2));
    }
}
