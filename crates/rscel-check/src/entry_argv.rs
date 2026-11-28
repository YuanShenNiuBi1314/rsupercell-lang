//! 入口 Cell 的 argv 实参承载检查（§11.3）—— `RSC-W003`。
//!
//! 判据来自 [`rscel_parser::argv`]，与 `rscel-gen` 决定「这一位生成什么取值表达式」
//! 用的是**同一个函数**。这是 `docs/05` P1-5 那条静默降级的修法：白名单从前只写在
//! `codegen.rs` 里，check 层看不见它 ⇒ 用户的命令行实参被丢掉而 `rscel check` 零诊断。
//!
//! 覆盖两条形状，两条都是「契约期不报、跑起来才看得见」：
//! 1. 键类型 argv 承载不了（`Vec<i64>`、自定义 struct…）⇒ 生成物落 `Default::default()`；
//! 2. `Vec<String>` 与别的键混用 ⇒ 它不消费自己的位置，别的键与它读到同一批实参。
//!
//! **告警级、不阻断**（与 P1-3 把多余实参落成 `RSC-W004` 同口径）：把这两条升成错误会
//! 拦住今天能编译、能跑的程序 —— 而「入口键用 `Default` 型、Cell 体自己读输入」是合法写法
//! （§11.3 那句「接收参数类型必须 impl Default」正对着它），拦住它等于由批次替用户裁定。
//!
//! **运行期那一半按裁定只改了一格**（`docs/05` P1-13，2026-10-13 裁定取 (c)，2026-10-15 落地）：
//! 数值键的 `parse()` 失败现在**点名键与实参并退 2**，不再是静默变 `0`；而承载不了的键
//! 仍然丢实参落 `Default::default()` —— 候选 (b)「取不到就启动即报错」没被选。
//!
//! 只对**显式注解**的键判定。无注解的键类型要等 D2 的入边传播，而传播器 `TypeEnv` 在
//! gen 侧（check 不许依赖 gen），按「推不出就绝不猜」（§12.2）这里不替它编类型。

use rscel_parser::argv::{argv_carry, ArgvCarry};
use rscel_parser::diag::Diagnostic;
use rscel_parser::{PacketKey, Program};

use crate::analysis::codes;

/// 检查入口 Cell 的 receive 键能否由命令行实参承载。
///
/// 一个键最多贡献一条诊断；非入口 Cell 与本页无关（argv 只喂入口）。
pub fn check_entry_argv(program: &Program) -> Vec<Diagnostic> {
    let mut diags = Vec::new();

    // 入口的确定与 gen 的 `emit_main`、check 的 C6 同一个口径：`entry` 声明优先，
    // 否则退到 `cell main`。两者都没有时 C6 已经发过 E020，这里不再重复说话。
    let entry = program
        .entry
        .clone()
        .or_else(|| program.cells().find(|c| c.name == "main").map(|c| c.name.clone()));
    let Some(entry_cell) = entry.as_deref().and_then(|name| program.cell(name)) else {
        return diags;
    };

    let keys = &entry_cell.receive.keys;
    // `Vec<String>` 只有在入口 Cell 唯一的键时位置才说得通，所以混用的判据是「键数 > 1」。
    let multi_key = keys.len() > 1;
    for (i, key) in keys.iter().enumerate() {
        let Some(annot) = &key.ty else { continue };
        match argv_carry(&annot.text) {
            ArgvCarry::Uncarryable => {
                diags.push(uncarryable_diag(entry_cell.name.as_str(), key, &annot.text));
            }
            ArgvCarry::Rest if multi_key => {
                diags.push(rest_mixing_diag(entry_cell.name.as_str(), keys, i));
            }
            ArgvCarry::Rest | ArgvCarry::Single(_) => {}
        }
    }

    diags
}

/// 形状 1：类型承载不了。
fn uncarryable_diag(entry: &str, key: &PacketKey, ty_text: &str) -> Diagnostic {
    Diagnostic::warning(
        codes::W003,
        format!("入口 Cell 的 receive 键 `{}` 带 `{ty_text}` 类型，命令行实参承载不了", key.name),
        key.span,
    )
    .with_detail(format!(
        "§11.3：argv 只能承载文本，白名单是 {}；\
         生成物这一位落 `Default::default()`，用户为该键传的实参会被丢弃且运行期不报错。\
         需要真实入参请改用白名单内的类型（`Vec<i64>` 这类元素不是文本的集合可以写成 \
         `Vec<String>`、再在 Cell 体里自己解析），或让 Cell 体自己读输入。",
        rscel_parser::argv::argv_whitelist_note(),
    ))
    .with_cell(entry)
}

/// 形状 2：`Vec<String>` 与别的键混用 ⇒ 位置重复。下标 `rest` 之外就是被牵连的那些键。
fn rest_mixing_diag(entry: &str, keys: &[PacketKey], rest: usize) -> Diagnostic {
    let others: Vec<&str> =
        keys.iter().enumerate().filter(|(i, _)| *i != rest).map(|(_, k)| k.name.as_str()).collect();
    let rest_key = &keys[rest];
    Diagnostic::warning(
        codes::W003,
        format!(
            "入口 Cell 的 receive 键 `{}` 是 `Vec<String>`，与其余 {others:?} 混用",
            rest_key.name
        ),
        rest_key.span,
    )
    .with_detail(
        "§11.3：`Vec<String>` 拿的是**整个** argv，且不消费自己的位置 ⇒ 排在它后面的键\
         仍从 `argv[1]` 起算，与它读到同一批实参（`receive(rest: Vec<String>, n: i64)` \
         配 `a b c d` 时 `n` 解析的是 \"b\" ⇒ 数值支会点名键与实参、退出码 2）。\
         请把 `Vec<String>` 用作入口 Cell 唯一的键，其余入参改成从 Cell 体里读。"
            .to_string(),
    )
    .with_cell(entry)
}
