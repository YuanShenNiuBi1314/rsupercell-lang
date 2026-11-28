//! §11.3：入口 Cell 的 receive 键能不能由命令行实参承载。
//!
//! 这里是全仓库**唯一一份** argv 白名单：
//! - `rscel-gen` 按 [`argv_carry`] 决定生成物那一位怎么取值；
//! - `rscel-check` 按同一个函数决定要不要发 `RSC-W003`。
//!
//! 为什么放在 parser：P1-5（`docs/05`）登记的那条静默降级，根因正是白名单当时只活在
//! `codegen.rs` 里，而 check 层看不见它 ⇒ 用户的实参被丢掉却零诊断。硬约束是
//! 「check 只依赖 parser」，所以能让 check 与 gen 共用同一份判定的唯一落点就是 parser。
//! 两边各抄一份必然漂移，这条是抄写成本为零、漂移成本是静默错误数据的那一类。
//!
//! 本模块只做**类型文本**的分类，不生成 Rust 代码、也不发诊断 ——
//! 转型表达式的形状归 [`ArgvScalar`] 的四个变体，消息文本归 check 层。

/// argv 承载得了的标量：按位置读 `__rsc_argv[i]` 之后怎么转型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgvScalar {
    /// `String`：直接取文本。
    Text,
    /// 数值（`i*` / `u*` / `f*` / `isize` / `usize`）：`parse()`，读不到或解析失败落 `0`。
    Number,
    /// `bool`：等于 `"true"` 或 `"1"` 才为真。
    Bool,
    /// `char`：取首字符。
    Char,
}

/// 一个入口 receive 键的注解类型在 argv 上的承载形状。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgvCarry {
    /// 占**一个**位置（`__rsc_argv[i]`），形态决定怎么转型。
    Single(ArgvScalar),
    /// `Vec<String>`：拿**整个** `__rsc_argv`，且按现行口径不消费自己的位置。
    Rest,
    /// argv 承载不了（`Vec<i64>`、自定义 struct、`Arc<T>` …）：生成物这一位落
    /// `Default::default()`，用户传的实参被丢弃。
    Uncarryable,
}

/// 按位置承载的标量类型 → 转型形态（`docs/02` §11.3 表的前四行）。
///
/// 顺序即 `RSC-W003` 消息里清单的顺序，所以新增类型只改这一张表。
pub const ARGV_SCALARS: &[(&str, ArgvScalar)] = &[
    ("String", ArgvScalar::Text),
    ("i8", ArgvScalar::Number),
    ("i16", ArgvScalar::Number),
    ("i32", ArgvScalar::Number),
    ("i64", ArgvScalar::Number),
    ("isize", ArgvScalar::Number),
    ("u8", ArgvScalar::Number),
    ("u16", ArgvScalar::Number),
    ("u32", ArgvScalar::Number),
    ("u64", ArgvScalar::Number),
    ("usize", ArgvScalar::Number),
    ("f32", ArgvScalar::Number),
    ("f64", ArgvScalar::Number),
    ("bool", ArgvScalar::Bool),
    ("char", ArgvScalar::Char),
];

/// 拿整个 argv 的类型（`docs/02` §11.3 表的第五行）。
pub const ARGV_REST_TYPES: &[&str] = &["Vec<String>"];

/// 注解文本的归一化：去首尾空白 + 去掉所有半角空格。
///
/// 沿用 gen 改造前的那一条口径（`ty.trim().replace(' ', "")`），**只**认半角空格：
/// 制表符参与的 `Vec\t<String>` 判成承载不了。这不是疏忽 —— 改成更宽的剥离会让
/// 既有生成物的取值形状发生变化，而那需要单独一轮判定。
fn normalize(ty: &str) -> String {
    ty.trim().replace(' ', "")
}

/// 判定注解类型文本 `ty` 能否由命令行实参承载。
///
/// 只对**显式注解**有意义：无注解的键类型由 D2 的六档来源决定，check 层看不见
/// `TypeEnv`（那是 gen 的推导器，check 不许依赖 gen），按「推不出就绝不猜」的口径
/// 不在这里替用户编一个类型。
pub fn argv_carry(ty: &str) -> ArgvCarry {
    let bare = normalize(ty);
    if let Some((_, scalar)) = ARGV_SCALARS.iter().find(|(name, _)| *name == bare.as_str()) {
        return ArgvCarry::Single(*scalar);
    }
    if ARGV_REST_TYPES.contains(&bare.as_str()) {
        return ArgvCarry::Rest;
    }
    ArgvCarry::Uncarryable
}

/// 白名单的逐字清单，给诊断消息用。
///
/// 从 [`ARGV_SCALARS`] / [`ARGV_REST_TYPES`] 现拼而不是另写一句人话：P1-5 的教训就是
/// 「白名单的第二份副本」，消息里那句清单也算第二份副本。
pub fn argv_whitelist_note() -> String {
    let mut names: Vec<&str> = ARGV_SCALARS.iter().map(|(name, _)| *name).collect();
    names.extend_from_slice(ARGV_REST_TYPES);
    names.join(" / ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_types_are_single_slot() {
        assert_eq!(argv_carry("String"), ArgvCarry::Single(ArgvScalar::Text));
        assert_eq!(argv_carry("i64"), ArgvCarry::Single(ArgvScalar::Number));
        assert_eq!(argv_carry("bool"), ArgvCarry::Single(ArgvScalar::Bool));
        assert_eq!(argv_carry("char"), ArgvCarry::Single(ArgvScalar::Char));
    }

    #[test]
    fn number_whitelist_is_the_pre_refactor_list() {
        // 下面那份字面量是**改造前** `codegen.rs::argv_expr_for_type` 的 `matches!` 分支原文
        // （`"i64" | "u64" | "isize" | "usize" | "i32" | "u32" | "i16" | "u16" | "i8" | "u8"
        //   | "f64" | "f32"`）。白名单下沉到本模块后，这条是「下沉没有改动承载集合」的凭据之一：
        // 生成物的取值表达式另由 `rscel-gen` 的 golden 测试逐字钉住，两处一起改才安全。
        for name in ["i64", "u64", "isize", "usize", "i32", "u32", "i16", "u16", "i8", "u8", "f64", "f32"] {
            assert_eq!(argv_carry(name), ArgvCarry::Single(ArgvScalar::Number), "{name} 应当按数值转型");
        }
        assert_eq!(
            ARGV_SCALARS.iter().map(|e| e.1).filter(|s| *s == ArgvScalar::Number).count(),
            12,
            "标量表里的数值类型数与改造前那份字面量不一致"
        );
    }

    #[test]
    fn spacing_is_normalized_but_tab_is_not() {
        assert_eq!(argv_carry(" Vec < String > "), ArgvCarry::Rest);
        assert_eq!(argv_carry("i64 "), ArgvCarry::Single(ArgvScalar::Number));
        // 半角空格之外的空白不剥：这一条钉住的是与改造前 `argv_expr_for_type` 逐字同口径。
        assert_eq!(argv_carry("Vec\t<String>"), ArgvCarry::Uncarryable);
    }

    #[test]
    fn rest_and_uncarryable() {
        assert_eq!(argv_carry("Vec<String>"), ArgvCarry::Rest);
        assert_eq!(argv_carry("Vec<i64>"), ArgvCarry::Uncarryable);
        assert_eq!(argv_carry("Arc<String>"), ArgvCarry::Uncarryable);
        assert_eq!(argv_carry("Config"), ArgvCarry::Uncarryable);
        assert_eq!(argv_carry(""), ArgvCarry::Uncarryable);
    }

    #[test]
    fn whitelist_note_lists_every_table_entry() {
        let note = argv_whitelist_note();
        for (name, _) in ARGV_SCALARS {
            assert!(note.split(" / ").any(|part| part == *name), "{name} 没进清单：{note}");
        }
        for name in ARGV_REST_TYPES {
            assert!(note.split(" / ").any(|part| part == *name), "{name} 没进清单：{note}");
        }
    }
}
