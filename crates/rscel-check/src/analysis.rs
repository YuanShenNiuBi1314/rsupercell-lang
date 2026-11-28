//! 跨检查共享的数据结构（§9.5 / §11）。
//!
//! 主要暴露：
//! - [`CellId`]：Cell 标识（用 `Ident` = String）。
//! - [`ContractTable`]：契约表（§9.5 / §11.1）。
//! - [`AnalysisResult`]：check 整体对外接口。

use std::collections::{BTreeSet, HashMap};

use rscel_parser::{Ident, Program};

use crate::contracts::build_contract_table;

/// check 侧的补充码（parser 的 `diag::code` 已有 E010/E011/E014/E020/E034/E036/E037/
/// E040–E044/E050/E060/E070/E080/E090/E900/E901/W001，那些一律用 `code::`，本模块只放
/// parser 表里没有的 §6 扩展与所有权子码）。
///
/// **不变式**（2026-10-12 契约码审计立的，`tests/code_registry_test.rs` 钉住）：本模块
/// 声明的**码值**不得与 `rscel_parser::diag::code` 里的任何一个相同。唯一的例外是
/// `E036` / `E037` —— 那两支与 parser 的「cell 名重复」/「多条 `entry`」撞号，属
/// `docs/05` P1-11 登记、等用户拍板的重编号面，拍板前**不许**悄悄改值或改名字。
///
/// **登记处 ≠ 发出方**（2026-10-17 随 `E054` 立的口径）：本模块是"check 层语义错误"这一段
/// 号的唯一登记处，但发出诊断的代码不必在 check 里 —— `E054` 的判据证据出自 `rscel-gen` 的
/// D2 求解器，而 check→parser 是唯一允许的依赖方向（硬约束），所以由同时依赖两侧的
/// `rscel-cli` 合成那条 `Diagnostic`。号仍登记在这里，用户看到的仍是同一段号。
///
/// 审计当场删掉的两个历史遗留（都零引用，别再按名字找它们）：
/// - `E034`：和 `code::E034` 同值同义，纯重复定义；
/// - `E038`：「接收/传参类型无法确定」这条规则实际由 gen 侧 `compile_error!` 的**纯文本**
///   实现，输出里没有 `RSC-E038` 这个码（`docs/02` §15.2 那一行如实写着）。
pub mod codes {
    // §6 扩展码
    pub const E035: u16 = 35; // jump sync 未创建/已 sync
    pub const E036: u16 = 36; // `jump recurse` 的 return 别名不是 Option<T> 声明（与 parser 撞号，见上）
    pub const E037: u16 = 37; // `read with` 变量的接收类型不是 Arc<T>（与 parser 撞号，见上）
    pub const E039: u16 = 39; // concurrent_limit 表达式无法 usize
    pub const E045: u16 = 45; // over 派生实例数与多包 receive 静态槽位不符
    pub const E046: u16 = 46; // 出口式 jump（plain）上挂了 return(...) / group / over / concurrent_limit
    pub const E047: u16 = 47; // 同一个 recurse 的返回值既用 return(...) 又用多包 receive 读取
    pub const E048: u16 = 48; // 带 when 的 plain jump × 本 Cell 的带键出口：那一条分支交不出返回键（§6.1，docs/05 P1-10）
    pub const E049: u16 = 49; // plain `jump` 给了多个目标：转移式出口一个实例只能去一个地方（§6.1，docs/05 P1-6）
                              // 注：50 归 parser 的 `code::E050`（C3 concurrent_limit 子依赖），
                              //     所以 and+over 多目标那一条跳到 51，不是漏号。
    pub const E051: u16 = 51; // `jump and … over …` 给了多个目标：over 与"每目标各一子组"的槽位映射未定义（§7.1，docs/05 P3）
    pub const E052: u16 = 52; // `jump recurse` 给了多个目标：一个子实例、一个 return 别名，多目标静默只跑第一个（§6.3，docs/05 P1-16）
    pub const E053: u16 = 53; // 多包 receive 别名在绑定作用域之外被引用（§6.5 + §3.5.2，docs/05 P1-21）
    pub const E054: u16 = 54; // 同一个无注解 receive 键从不同入边收到互相矛盾的类型（§12.1 + D2，docs/05 P1-28）
                              // 注：这一支的**发出方是 `rscel-cli`**，不是 check —— 判据的证据出自
                              //     `rscel-gen` 的 D2 求解器（入边实参的类型传播），而 check 只许依赖
                              //     parser（硬约束），拿不到那张表；cli 同时依赖两侧，所以由它合成诊断。
                              //     登记在本模块是因为号段与语义都属"check 层语义错误"这一族。
    pub const E055: u16 = 55; // 同一 Cell 内各条 `exit go with` 交回的键集不一致（§5.3 + §6.1，docs/05 P1-37）
                              //     字段表 = 全部出口的键并集（P1-24 拉齐扫描面之后并集也认块语句里那些），
                              //     而每条 `return` 只构造自己那几个键 ⇒ 键集不等必然有一句交不齐字段，
                              //     改前那一句走到 rustc 的 `E0063: missing field`（`build` 退 2）。
    pub const W002: u16 = 2;   // over 集合运行期未知
    pub const W003: u16 = 3;   // 入口 Cell 的 receive 键承载不了命令行实参（§11.3，`entry_argv`）
    pub const W004: u16 = 4;   // `jump and` 的实参没有任何目标 Cell 的 receive 键接收它（§7.1）

    // §11.4 所有权子码
    pub const E061: u16 = 61;
    pub const E062: u16 = 62;
    pub const E063: u16 = 63;
    pub const E064: u16 = 64;
}

/// Cell 标识（直接复用 `Ident`；不引入新类型以便 [`Program::cell`] 的 `&str` 查询兼容）。
pub type CellId = Ident;

/// 一个 Cell 的输入键（裸键形式；包限定键见 [`crate::contracts::resolve_receive_keys`]）。
pub type InputKey = Ident;

/// 一个 Cell 的输出键（exit go with 收集的键集）。
pub type OutputKey = Ident;

/// 一条 jump 边的传入键集（按 key 推导，§9.1）。
#[derive(Debug, Clone, Default)]
pub struct EdgeKeys {
    /// 边使用的键名（顺序与 jump.args 对齐）。
    pub keys: Vec<Ident>,
    /// `kind == Loop` 时该字段被忽略。
    pub kind_is_loop: bool,
}

/// 全局契约表（§9.5）。
#[derive(Debug, Clone, Default)]
pub struct ContractTable {
    /// cell → 输入键（裸键形式，包限定键独立保留）。
    pub cell_inputs: HashMap<CellId, Vec<InputKey>>,
    /// cell → 输出键（exit 键集并集）。
    pub cell_outputs: HashMap<CellId, Vec<OutputKey>>,
    /// 每条 jump 边（按 cell + stmt_index 标识）的传入键集。
    pub edge_keys: HashMap<(CellId, usize), EdgeKeys>,
    /// `jump and` 创建的 group → 子 Cell 名集合（用于 E043/E044/E050）。
    pub group_members: HashMap<Ident, Vec<CellId>>,
    /// Cell 是否"只可能 die"（无任何 exit go with）——多包 receive 缺键时用。
    pub only_dies: HashMap<CellId, bool>,
}

impl ContractTable {
    /// 仅构造空表（用于 gen 层；check 阶段用 [`build_contract_table`]）。
    pub fn empty() -> Self {
        ContractTable::default()
    }
}

/// 跨检查分析结果。
#[derive(Debug, Clone, Default)]
pub struct AnalysisResult {
    /// 契约表（§11.1）。
    pub contracts: ContractTable,
    /// 入口可达的 Cell 集合（C6）。
    pub reachable: BTreeSet<CellId>,
    /// 全局依赖图（jump and 子实例间；用于 C3）。
    pub depends: HashMap<CellId, BTreeSet<CellId>>,
}

impl AnalysisResult {
    pub fn new() -> Self {
        AnalysisResult::default()
    }

    /// 仅做契约表构建（供其他模块按需复用）。
    pub fn contracts(program: &Program) -> ContractTable {
        build_contract_table(program)
    }
}