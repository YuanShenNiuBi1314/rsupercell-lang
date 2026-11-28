//! D2 接收类型来源：**注解优先；否则从入边实参做局部类型传播；推不出则报错要求注解**。
//!
//! 依据《RSupercell开发说明》§3.4.1（`receive` 允许无注解）与 `docs/00-内存模型与选型报告.md`
//! 的 **D2** 裁定。S2（静态类型化调用约定）决定了 Cell 签名必须写具体类型：
//! `async fn cell_a(x: <具体类型>) -> Option<Ret_a>`。而 Rust 的 item 签名**不允许** `_`
//! 占位（E0121），所以本模块是 S2 的必要前提，而非可选增强。
//!
//! 推导顺序（先命中先用）：
//! 1. `receive(<key>: <ty>)` 的**显式注解**——永远优先，不参与传播；Cell 内 `let <name>: <ty> = …`
//!    的注解同性质（也是用户已经写下的权威事实），写在 §3.5.2 块语句**里**的同样算；
//! 2. **入边实参**传播：`jump a go with(<expr> -> k)` 决定 `cell a` 的键 `k` 的类型；
//!    `jump and a over <coll>` 的**集合元素**也算一条入边（§7.1 的等价展开真把它发进
//!    目标那一个空着的形参位），但只认 `<coll>` 推得出 `Vec<T>` 的情形；
//! 3. 用户写在表达式上的消歧 `<expr> as <ty>`；
//! 4. **`extern rust` 里声明的 `fn f(..) -> T`**：调用点 `f(..)` 的类型就是签名写的 `T`
//!    （与规则 1 同性质——都是用户已经写下的权威注解，只是书写位置在 Rust 侧）；写在
//!    §3.5.2 块语句**里**的那份声明同样算，且按词法作用域**遮蔽**外层同名 `fn`；
//! 5. 表达式字面量 / 构造器 / 运算符的**字面推导**；
//! 6. Cell 内 `let` 绑定的右值递归 —— 写在 §3.5.2 块语句**里**的那条 `let` 也算。
//!
//! 规则 1 与规则 6 那两条 `let` 来源**共用一次查找**：先按引用位置定出"哪一个绑定算数"，
//! 再看它自己写没写注解（写了就用注解 = 规则 1，没写就递归它的右值 = 规则 6）。
//! 位置判据 = Rust 的词法作用域（[`Scope`]）：内层块遮蔽外层、同一层里靠后的遮蔽靠前的、
//! 已经闭合的花括号里的绑定对块外不可见。所以同一个名字在一份 Cell 里可以按引用点各得一个
//! 类型（`docs/05` P1-27 ② (a)），不再需要"顶层优先"那条保守回落。
//! 规则 4 走的是**同一条**位置链（`docs/05` P1-27 ② (c)），只多一级回落：本 Cell **顶层**的
//! 声明不看位置也算 —— Rust 的 item 在函数体里是提升的，而链上只带引用点之前的片段。
//!
//! **推不出时返回 `None`，由生成阶段发出 `compile_error!` 要求用户加注解**——
//! 绝不猜一个类型：猜错会静默改变语义（`i64` ↔ `u64` ↔ `f64`），比报错危险得多。
//! 规则 4 的实现因此采取「认不出就不登记」的姿态：签名扫描只在**完全确定**返回类型
//! 文本时才登记，**同一层**同名 fn 出现不同返回类型记为歧义并一律回落（跨层不是歧义而是
//! 遮蔽，内层赢；程序顶层那一张表仍按歧义处置）。

use std::collections::{HashMap, HashSet};

use rscel_parser::{Arg, CellDef, Ident, JumpKind, JumpStmt, OverOp, Program, RawBlock, RawBlockPart, Span, Stmt};

/// 程序级类型环境。
///
/// `declared[(cell, key)]` = 目标 Cell 某个 receive 键的 Rust 类型文本。
/// `extern_fns[名]` = 顶层 `extern rust{}` / 顶层 Rust item 里声明的 `fn` 的返回类型。
/// `approx` = `declared` 里那些**类型文本出自近似规则**的键（见 [`Resolve::Approx`]）。
#[derive(Debug, Default)]
pub struct TypeEnv {
    declared: HashMap<(Ident, Ident), String>,
    extern_fns: HashMap<String, ExternRet>,
    approx: HashSet<(Ident, Ident)>,
}

/// 一次推导的结果：类型文本 + 它是不是**权威**的。
///
/// `Exact` = 类型文本出自用户写下的事实（注解、`fn` 签名、`as` 消歧）或字面量本身
/// （`7i64` / `"s".to_string()` / `.len()`），换个人来推也是同一个答案。
/// `Approx` = 出自 [`operator_type`] 那条**按运算符猜**的规则：`a + b` 一律当 `i64`，
/// 而 Rust 里 `usize + usize`、`String + &str` 都合法 ⇒ 它可能对也可能错。
///
/// 为什么要分（`docs/05` P1-28）：生成签名用的是同一套推导，所以"推错了"通常自己就会
/// 撞 rustc 的类型不匹配，不会静默改语义。但**两条入边互相矛盾**那一格要拿推导结果
/// 当"程序自相矛盾"的证据去拒绝构建 —— 证据里混进一条近似值就可能把合法程序挡在门外
/// （实测形状：一条边 `items.len()` 推 `usize`、另一条边 `a.len() + b.len()` 真实类型也是
/// `usize` 而被推成 `i64`）。⇒ 冲突判定只认两侧都 `Exact` 的格；`Approx` 只用于
/// "推不出就要求注解"那一支（那里猜错的代价是多问一句，不是误判程序矛盾）。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Resolve {
    Exact(String),
    Approx(String),
}

impl Resolve {
    fn ty(&self) -> &str {
        match self {
            Resolve::Exact(t) | Resolve::Approx(t) => t,
        }
    }

    fn is_exact(&self) -> bool {
        matches!(self, Resolve::Exact(_))
    }

    /// 把子表达式的推导结果套一层壳（`Vec<T>` / `Arc<T>`）：壳是确定的，
    /// 权威性完全由里面那一层决定。
    fn wrapped(self, f: impl FnOnce(String) -> String) -> Resolve {
        match self {
            Resolve::Exact(t) => Resolve::Exact(f(t)),
            Resolve::Approx(t) => Resolve::Approx(f(t)),
        }
    }
}

/// 一个 fn 名在可见范围内解析出的返回类型。
#[derive(Clone, Debug, PartialEq, Eq)]
enum ExternRet {
    /// Rust 类型文本（唯一，或多个同签名声明的一致结果）。
    Known(String),
    /// 同名 fn 携带**不同**的返回类型：调用点究竟指向哪一个无法判定 → 不猜。
    Ambiguous,
}

impl TypeEnv {
    /// 查询 `cell` 的 receive 键 `key`（**键名**，非别名）的类型。
    pub fn declared_type(&self, cell: &str, key: &str) -> Option<&str> {
        self.declared.get(&(cell.to_string(), key.to_string())).map(String::as_str)
    }

    /// [`Self::declared_type`] 带权威性：那个类型文本是不是 `Exact` 推出来的。
    ///
    /// 键不在表里时答 `true`（没有值可以怀疑）；只有**登记过且来自近似规则**的键答 `false`。
    fn declared_exact(&self, cell: &str, key: &str) -> bool {
        !self.approx.contains(&(cell.to_string(), key.to_string()))
    }

    /// 登记一条推导出来的类型（`build` 的入边那一支用）。
    ///
    /// 只在**这个键还没有值**时写入 —— "第一条边签下槽位类型"是既有口径，本函数不改它；
    /// 两条边签下不同类型这件事由 [`TypeEnv::receive_type_conflicts`] 单独点名（P1-28），
    /// 不在这儿顺手覆盖，否则生成物的签名会随扫描顺序换一个答案。
    fn record_derived(&mut self, cell: Ident, key: Ident, r: Resolve) {
        let slot = (cell, key);
        if self.declared.contains_key(&slot) {
            return;
        }
        if !r.is_exact() {
            self.approx.insert(slot.clone());
        }
        self.declared.insert(slot, r.ty().to_string());
    }

    /// 一个 Cell 的 receive 别名 → 键名映射。
    ///
    /// `receive(a, b) as (x, y)` → `x→a`、`y→b`（§3.4.1 规则 2：省略 `as` 时别名 = 键名）。
    fn alias_to_key(cell: &CellDef) -> HashMap<&str, &str> {
        let mut m = HashMap::new();
        for (i, key) in cell.receive.keys.iter().enumerate() {
            // 包限定键 `g1.W1.A` 在裸键传播里按裸名 `A` 匹配（§9.4 的槽位解析在 check 层）。
            let alias: &str = match cell.receive.aliases.get(i) {
                Some(a) => a.as_str(),
                None => key.name.as_str(),
            };
            m.insert(alias, key.name.as_str());
        }
        m
    }

    /// 调用点可见的 `fn <name>` 的返回类型（D2 规则 4）。
    ///
    /// 三级查表，顺序就是 Rust 的词法作用域：
    /// 1. **引用点那一层的可见片段**（[`Scope`] 的链）—— 块内 `fn` 遮蔽 Cell 顶层与程序顶层的
    ///    同名 item，同一层里靠后的遮蔽靠前的（[`fn_return_in`]，`docs/05` P1-27 ② (c)）；
    /// 2. **本 Cell 顶层的全部声明**，不看位置 —— Rust 的 item 在函数体里是**提升**的，写在引用点
    ///    之后的 `fn` 照样可见（样例 `s36`）；而链上只带引用点**之前**的片段，所以这一级省不得，
    ///    省了就把今天编得过的程序打回"要求注解"，那不是加性改动；
    /// 3. **程序顶层**的 `extern rust{}` / 顶层 Rust item（对所有 Cell 可见）。
    ///
    /// 任一级报歧义就返回 `None`（要求用户改用 `as <类型>` 或加 receive 注解），**不回落下一级**：
    /// 内层那一处才是调用点真正指向的声明，它自己认不出时拿外层的来答等于猜。
    fn fn_return_type(&self, cell: &CellDef, name: &str, visible: &[&str]) -> Option<String> {
        match fn_return_in(visible, name) {
            Some(ExternRet::Known(ty)) => return Some(ty),
            Some(ExternRet::Ambiguous) => return None,
            None => {}
        }
        match cell_fn_returns(cell).get(name) {
            Some(ExternRet::Known(ty)) => return Some(ty.clone()),
            Some(ExternRet::Ambiguous) => return None,
            None => {}
        }
        match self.extern_fns.get(name) {
            Some(ExternRet::Known(ty)) => Some(ty.clone()),
            _ => None,
        }
    }

    /// 在 `cell` 的上下文里推导表达式 `text` 的 Rust 类型。
    ///
    /// `scope` = `text` 那个**引用点**的词法位置（[`Scope`]）：规则 1 与规则 6 共用的一次
    /// `let` 查找靠它定"哪一个绑定算数"。递归子表达式沿用同一个位置 —— `(a + b)`、
    /// `x.clone()`、`vec![a, ..]` 里的名字与外层表达式写在同一处。
    pub fn resolve_in(&self, cell: &CellDef, text: &str, scope: &Scope) -> Option<String> {
        self.resolve_in_f(cell, text, scope).map(|r| r.ty().to_string())
    }

    /// [`Self::resolve_in`] 带权威性（[`Resolve`]）：冲突判定用它，生成签名用不带的那一个。
    fn resolve_in_f(&self, cell: &CellDef, text: &str, scope: &Scope) -> Option<Resolve> {
        self.resolve_f(cell, text, &scope.texts)
    }

    /// [`Self::resolve_in`] 的内层。收**切片**而不是收 `Scope`：右值递归要把链截短到
    /// "那条 `let` 自己所在的位置"，切片能直接截，不必每跳再拷一个 Vec。
    ///
    /// 每一支都交代自己给出的类型文本是**权威**的还是**近似**的。近似只有一处来源
    /// （第 7 步那条按运算符猜的规则），其余各支要么是用户写下的事实、要么是字面量本身；
    /// 套壳（`Vec<T>` / `Arc<T>`）与递归（括号、`.clone()`、右值）沿用里层的权威性。
    fn resolve_f(&self, cell: &CellDef, text: &str, visible: &[&str]) -> Option<Resolve> {
        let t = text.trim();

        // 1) 命中本 Cell 的 receive 别名/键名 → 查环境（注解或入边传播的结果）
        if rscel_parser::ast::is_plain_ident(t) {
            let a2k = Self::alias_to_key(cell);
            if let Some(key) = a2k.get(t) {
                if let Some(ty) = self.declared_type(&cell.name, key) {
                    // 权威性跟着表里那一条走：它当初若是近似推出来的，这一跳也还是近似。
                    return Some(if self.declared_exact(&cell.name, key) {
                        Resolve::Exact(ty.to_string())
                    } else {
                        Resolve::Approx(ty.to_string())
                    });
                }
            }
        }

        // 2) 括号包裹：`(a + b)` → 递归
        if let Some(inner) = strip_outer_parens(t) {
            return self.resolve_f(cell, inner, visible);
        }

        // 3) 用户主动消歧：`<表达式> as <类型>`（这也是类型错误提示里建议的写法）
        if let Some((_, rhs)) = t.rsplit_once(" as ") {
            let rhs = rhs.trim();
            if is_rust_type_name(rhs) {
                return Some(Resolve::Exact(rhs.to_string()));
            }
        }

        // 3.5) 调用点 `f(<args>)`：`f` 在**引用点那一层**看得见的 `extern rust` / 透传文本里有
        //      `fn f(..) -> T` 声明时，类型就是签名上写明的 `T`（块内声明遮蔽外层同名 item）。
        if let Some(name) = call_target(t) {
            if let Some(ty) = self.fn_return_type(cell, name, visible) {
                return Some(Resolve::Exact(ty));
            }
        }
        // 4) 字面量后缀：`5i64` / `0.5f64`
        if let Some(ty) = literal_suffix_type(t) {
            return Some(Resolve::Exact(ty));
        }

        // 5) 字面量与构造器
        if let Some(ty) = literal_type(t) {
            return Some(Resolve::Exact(ty));
        }

        // 6) `Arc::new(<x>)` / `Rc::new(<x>)` → `Arc<T>` / `Rc<T>`
        if let Some(inner) = wrapper_call(t, "Arc::new") {
            return self.resolve_f(cell, inner, visible).map(|r| r.wrapped(|t| format!("Arc<{t}>")));
        }
        if let Some(inner) = wrapper_call(t, "Rc::new") {
            return self.resolve_f(cell, inner, visible).map(|r| r.wrapped(|t| format!("Rc<{t}>")));
        }

        // 6) `Vec::new()` → 元素类型未知（无注解时报错要求用户写明）；
        //     `vec![a, b, ..]` → 由首元素推 `Vec<T>`
        if t == "Vec::new()" {
            return None;
        }
        if let Some(elems) = slice_literal(t) {
            let first = elems.first()?.trim();
            return self.resolve_f(cell, first, visible).map(|r| r.wrapped(|t| format!("Vec<{t}>")));
        }

        // 6b) 常见构造器 / 方法调用
        if t == "String::new()" || t == "String::default()" || t.starts_with("String::from(") {
            return Some(Resolve::Exact("String".into()));
        }
        if t.ends_with(".to_string()") || t.ends_with(".to_owned()") {
            return Some(Resolve::Exact("String".into()));
        }
        if t.ends_with(".len()") {
            return Some(Resolve::Exact("usize".into()));
        }
        if let Some(recv) = t.strip_suffix(".clone()") {
            // `x.clone()` 与 `x` 同型（对 Copy/POD 与堆类型都成立）。
            return self.resolve_f(cell, recv.trim(), visible);
        }

        // 7) 运算符：先判比较（bool），再判算术（i64）—— 本模块**唯一**一条近似规则：
        //    `a + b` 的真实类型由两侧决定（`usize + usize`、`String + &str` 都合法），
        //    这里一律答 `i64`；`contains` 式的判定还会把 `f(a == b) + 1` 看成 `bool`。
        //    拿去当签名时错了必然撞 rustc（Rust 没有隐式数值转换 ⇒ 不会静默改语义），
        //    但当"两条入边互相矛盾"的证据就可能误伤合法程序 ⇒ 标 `Approx`，理由见 [`Resolve`]。
        if let Some(ty) = operator_type(t) {
            return Some(Resolve::Approx(ty.to_string()));
        }

        // 7.5) 位置正确的那一个 `let <name>` 绑定 —— D2 规则 1（注解）与规则 6（右值递归）
        //      **共用这一次查找**：先由引用位置定出哪一个绑定算数，再看它自己写没写注解。
        //
        // 为什么不再"注解全局先于右值"（改前的两步）：那样会让**外层**那条带注解的绑定顶替
        // 引用点真正取用的**内层**无注解绑定 —— `let v: Vec<i64> = …` 在顶层、
        // `if c { let v = 7i64; jump w go with(v -> x); }` 在块里时，改前给 `w.x` 签 `Vec<i64>`
        // 而实参是 `i64`，撞 rustc E0308（样例 `s27` 那一族）。绑定之争只能由位置裁，
        // 裁完再谈类型来源，这才是 Rust 自己的顺序（`docs/05` P1-27 ② (a)）。
        // 定下来那一条绑定**自己写了注解就用注解**、不去递归它的右值：`let y: i64 = rsc_slow(x).await;`
        // 的右值是任意 Rust 表达式，推导器看不懂，而用户已经写下了权威事实（P0-2 那一条的老理由）。
        if rscel_parser::ast::is_plain_ident(t) {
            if let Some((binding, at)) = visible_let(visible, t) {
                if let Some(ty) = binding.annotation {
                    return Some(Resolve::Exact(ty));
                }
                // 右值递归只看"那条 `let` 自己那一处"看得见的片段（= 链上 `at` 及其之后）：
                // 比它靠后的绑定在那一点还没生效，拿它当答案等于把一个 Rust 会报 E0425 的
                // 引用说成"推得出类型"（样例 `s30`）。
                return self.resolve_f(cell, &binding.rhs, &visible[at..]);
            }
        }

        None
    }

    /// 由全程序入边实参传播类型，得到最终环境。
    ///
    /// 传播是**不动点迭代**：入边实参本身可能是另一个 Cell 的无注解形参
    /// （`cell a: receive(x);` ← `cell b: receive(x); jump a go with(x -> y);`），
    /// 单遍会漏。类型图无环时最多 |cells| 轮收敛，故设上界防死循环。
    pub fn build(program: &Program) -> TypeEnv {
        // 种子：所有显式注解（§3.4.1 的 `receive(<key>: <ty>)`）。
        let mut env = TypeEnv::default();
        for cell in program.cells() {
            for key in &cell.receive.keys {
                if let Some(ty) = &key.ty {
                    env.declared
                        .insert((cell.name.clone(), key.name.clone()), ty.text.trim().to_string());
                }
            }
        }

        // 种子之二：顶层 `extern rust {}` / 顶层 Rust item 里声明的 fn 返回类型（规则 4）。
        // 顶层 item 对**所有** Cell 可见，所以进程序级表；Cell 内的 fn 按需单独扫
        // （见 [`TypeEnv::fn_return_type`]），不并进这张表，否则会跨作用域误采纳。
        for r in program.global_rust() {
            collect_fn_returns(&r.text, &mut env.extern_fns);
        }

        // 不动点传播：每轮扫描所有入边。
        let max_rounds = program.cells().count() + 1;
        for _ in 0..max_rounds {
            let before = env.declared.len();
            for src in program.cells() {
                // 扫描面 = 顶层 + §3.5.2 块语句里嵌套的那些 `jump`（`docs/05` P1-23）。
                // 判据与上面 `multi_pkg_types` 用 `cell_jumps_scoped` 是同一条（P1-20 那句裁定）：
                // gen 递归发射块语句，块里那条 `jump … go with(7i64 -> x)` 真会发一次跨 Cell
                // 调用，所以它是目标键的一条**合法入边**；只扫顶层会把这类合法程序打成
                // D2 那句"推不出就要求注解"（实测 `build` 退 2），而它本来推得出。
                // 每条边都带上它**自己那个引用点**（P1-27 ② (a)）：同一份 Cell 里两条边可以
                // 各取一个同名绑定，实参的类型由写它的那一处决定，不由"整份 Cell 里第一个"决定。
                for (j, scope) in cell_jumps_scoped(src) {
                    // `jump loop` 不跨 Cell 传递（§9.2 按位置刷新本 Cell 形参），
                    // 其余三种形态都是对 `targets` 里每个 Cell 的入边。
                    if j.kind == JumpKind::Loop {
                        continue;
                    }
                    for target in &j.targets {
                        // 目标 Cell 必须存在（不存在的目标由 E044/E040 在 check 层报）。
                        if program.cell(target).is_none() {
                            continue;
                        }
                        for arg in &j.args {
                            let key = arg.effective_key();
                            if key.is_empty() {
                                continue; // 无显式键名 → E040 由 check 层报
                            }
                            if env.declared_type(target, &key).is_some() {
                                // 注解优先，**推导值也**不被后到的边覆盖：签名只能有一个，
                                // 换谁赢都由扫描顺序决定，那才是真的不确定。两条边推出**不同**
                                // 类型这件事不在这里改表，而是由 [`TypeEnv::receive_type_conflicts`]
                                // 在收敛之后单独点名（`docs/05` P1-28 ⇒ RSC-E054）。
                                continue;
                            }
                            if let Some(r) = env.resolve_in_f(src, &arg.expr.text, &scope) {
                                env.record_derived(target.clone(), key.clone(), r);
                            }
                        }
                    }
                    // §7.1 的 over 元素也算这条边的入边（`docs/05` P1-26）。放在同一圈里
                    // 而不是最后补一趟：集合变量本身可能是又一个无注解键（`receive(items)`
                    // 由上游喂 `Vec<i64>`），元素类型要靠不动点接力才推得出。
                    if let Some((t, key)) = over_item_slot(program, j) {
                        if env.declared_type(t, &key).is_none() {
                            if let Some(r) = over_element_type(&env, src, j, &scope) {
                                env.record_derived(t.to_string(), key, r);
                            }
                        }
                    }
                }
            }
            if env.declared.len() == before {
                break; // 收敛
            }
        }

        // 多包 receive `g1.W2.A`：类型来自组内派生实例 Cell 的 Ret 结构体里 `A` 字段
        // （S4 late binding——`g1` 在 body 内才创建，receive 却位于函数入口，
        //  所以这不是普通"入边实参"，而是"兄弟实例输出契约"）。
        for ((cell, key), r) in multi_pkg_types(program, &env) {
            env.record_derived(cell, key, r);
        }
        env
    }
}

/// 一个**引用点**（`jump` 实参 / `over` 集合 / `exit` 实参写在源文本里的那一处）的词法位置。
///
/// `texts` 是这一点上看得见的透传文本片段，按**查找优先级**排列 —— 不是按源文本顺序：
/// 最内层那一层的片段在前，同一层里**靠后**的片段在前。于是"第一个命中的片段"就是 Rust
/// 词法作用域下真正生效的那一个绑定（内层遮蔽外层、同层靠后遮蔽靠前）。已经闭合的花括号里的
/// 片段**不进**块外那个引用点的链 ⇒ "引用点在内层之外时仍走外层"（`docs/05` P1-27 ② (a)）。
///
/// 为什么按"片段顺序"而不按字节偏移：`Span` 只有 `(file, line, col, len)`，而 `span.rs` 自己
/// 写明跨行时 `len` 是**近似值** ⇒ 拿它做包含判定要靠不住的算术；块与语句在 AST 里本来就是
/// 有序的，"在引用点之前 / 之外"用顺序就能精确表达，还能顺带表达"隔着一层已闭合的花括号"。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope<'a> {
    texts: Vec<&'a str>,
}

/// 一个 Cell 里的**全部** DSL `jump`，各带它自己那个引用点：顶层 + §3.5.2 块语句里嵌套的
/// （按源文本顺序，递归）。
///
/// 为什么传播侧也要递归（`docs/05` P1-20，2026-10-16 裁定「块语句就是 group 与多包 receive
/// 别名的绑定作用域」）：gen 对块语句是递归发射的（`emit_rust_block` → `emit_stmt` →
/// `emit_jump`），块里那条 `jump and … group g1` 会实打实地造出一个组、发一次 `wait()`，
/// 于是 `receive(g1.W1.A)` 的解包类型必须能从它推出来。改前这里只扫顶层 `cell.body`，
/// 块里创建的组在这张表里是空的 ⇒ 无注解的多包键落到 D2 那句"推不出就要求注解"上，
/// 实测 `build` 退 2 报 `cell \`main\` 的 receive 键 \`A\`（别名 \`a\`）无法确定类型`。
///
/// 与 `rscel-check` 里那条同名扫描**各写一份**：依赖方向是 check→parser、gen→parser，
/// gen 不许依赖 check（硬约束），所以两侧只能各自复写同一条判据。
///
/// 本函数有两个调用点，用的是**同一条**判据：`multi_pkg_types`（多包键那一支，P1-20；
/// 它只要 `jump` 本身，不看引用点）与 `TypeEnv::build` 的入边实参那一支（P1-23 扩的扫描面，
/// P1-27 ② (a) 起带上引用点）。P1-20 那批故意只改了前者（一轮只动一个因素，撤除打靶的
/// 归因才干净），后面两批把后者跟上。
fn cell_jumps_scoped(cell: &CellDef) -> Vec<(&JumpStmt, Scope<'_>)> {
    let mut out = Vec::new();
    walk_scoped(cell, &mut |stmt, visible| {
        if let Stmt::Jump(j) = stmt {
            out.push((j, Scope { texts: visible.to_vec() }));
        }
    });
    out
}

/// 按源文本顺序遍历一个 Cell 的**全部**语句（顶层 + 块内，递归），每条都带上它那一处的
/// 可见片段链。只有 `jump` 与 `exit` 这两类引用点会用到链，但遍历本身不分类型 ——
/// 少一条分支就少一处"扫描面在两个消费方之间走歪"的机会。
fn walk_scoped<'a, F: FnMut(&'a Stmt, &[&'a str])>(cell: &'a CellDef, visit: &mut F) {
    walk_stmts(&cell.body, &[], visit);
}

/// 一层里的遍历：`outer` = 从外层带进来的链（已按优先级排好），本层新出现的片段**插到最前**
/// （同层靠后的优先级更高）。片段只在它**之后**的引用点上可见 ⇒ 先 `visit`、后 `insert`。
fn walk_stmts<'a, F: FnMut(&'a Stmt, &[&'a str])>(
    body: &'a [Stmt],
    outer: &[&'a str],
    visit: &mut F,
) {
    let mut chain: Vec<&'a str> = outer.to_vec();
    for stmt in body {
        if let Stmt::RustBlock { block } = stmt {
            walk_block(block, &chain, visit);
        } else {
            visit(stmt, &chain);
        }
        if let Some(text) = visible_text(stmt) {
            chain.insert(0, text);
        }
    }
}

/// §3.5.2 块语句里的遍历。判据与 [`walk_stmts`] 同一条，只是块内一条 Rust 语句在 parser 里
/// 落成 `RawBlockPart::Text`（DSL 关键字之外的文本一律按 `;` / `{` 切开），块与块之间的 glue
/// （`} else `）也是 `Text`，而块内再透传的 `Stmt::RawRust` 与 D6 允许的块内 `extern rust{}`
/// 是另外两种写法 —— 三种都要认，嵌套块继续递归。生成器对块是递归发射的，类型侧的扫描
/// 也必须递归到底。
fn walk_block<'a, F: FnMut(&'a Stmt, &[&'a str])>(
    block: &'a RawBlock,
    outer: &[&'a str],
    visit: &mut F,
) {
    let mut chain: Vec<&'a str> = outer.to_vec();
    for part in &block.parts {
        match part {
            RawBlockPart::Text(t) => chain.insert(0, &t.text),
            RawBlockPart::Stmt(stmt) => {
                if let Stmt::RustBlock { block } = stmt {
                    walk_block(block, &chain, visit);
                } else {
                    visit(stmt, &chain);
                }
                if let Some(text) = visible_text(stmt) {
                    chain.insert(0, text);
                }
            }
        }
    }
}

/// 一条语句给**它之后**的引用点贡献哪一段可见文本（= 它写下的那些 `let` 落在哪一层）。
///
/// - `RustBlock` 什么都不贡献：块里的绑定随块结束就出作用域（Rust 词法作用域）。这一条就是
///   "块里绑的名字不许漏到块外那个引用点上"的判据（样例 `s23`）。
/// - `ExternRustBlock` 贡献 `body.text`（parser 存的是**花括号内部**那一段，见
///   `parse_extern_rust_block` 的文档），与生成器逐字同源：`emit_stmt` 把那一段直接写进 Cell
///   函数体、**不补花括号**，所以它里面的 `let` 就是本层的一条普通绑定（样例 `s28` / `s29`）。
fn visible_text(stmt: &Stmt) -> Option<&str> {
    match stmt {
        Stmt::RawRust(r) => Some(&r.text),
        Stmt::ExternRustBlock { body, .. } => Some(&body.text),
        _ => None,
    }
}

/// 一个 Cell 的**全部** `exit go with` 实参，各带它自己那个引用点（顶层 + §3.5.2 块语句里，
/// 按源文本顺序，递归）。
///
/// 为什么扫描面必须递归（`docs/05` P1-24，2026-10-19 批次裁定）：`emit_stmt` 对块语句是
/// **递归发射**的，块里那条 `exit` 照样落成一句 `return Some(Ret_<名> { 键: 实参 })`，而
/// `Ret_<名>` 的字段表正是由这张表拼出来的 ⇒ 表里少收一条 `exit`，生成物就少一个字段，
/// 用户拿到的是 rustc 的 `E0560: struct \`RetMain\` has no field named \`v\``（改前实测
/// `{ exit go with(9i64 -> v); }` 收尾：`check` 退 0、`build` 退 2）。字段表与发射出去的每一句
/// `return` 之间没有第二种自洽填法：把缺失的字段补成 `Option` 会改 §6.1 的返回契约，
/// 用 `Ret::default()` 填零是 E048 那次裁定里明令禁止的静默降级（D2「绝不猜」同一条红线）。
///
/// 三个消费方共用它，判据才不会写歪：本模块的 `exit_key_type`（多包 receive 的类型来源）、
/// codegen 的 `collect_type_errors`（`exit` 实参推不出就报错要求注解）与 `collect_outputs`
/// （字段表）。后两者之间那句 `.expect(..)` 靠的正是"两处走的是同一张表"。
///
/// **这一张表只管键集，不管终止性**：`collect_outputs` 收的是"哪些字段会被构造"，而"这个 Cell
/// 有没有出口"由 `codegen::cell_has_explicit_exit` 单独判（口径 = §3.7 / §5.3，只认无块头块
/// 以无条件出口收尾那一格，带块头的 `if c { exit … }` 不算）。两者不相干是有原因的：一条不终止
/// 的 `exit` 仍然会发射、仍然需要一个字段来构造，而它不保证本实例走到那里。
pub fn cell_exit_args(cell: &CellDef) -> Vec<(&[Arg], Scope<'_>)> {
    let mut out = Vec::new();
    walk_scoped(cell, &mut |stmt, visible| {
        if let Stmt::Exit { args, .. } = stmt {
            out.push((args.as_slice(), Scope { texts: visible.to_vec() }));
        }
    });
    out
}

/// `jump and <恰好一个目标> … over <coll> …` 里，over 元素落进目标的哪一个 receive 键。
///
/// 落位规则与生成器**逐字同源**（`codegen::emit_group_spawn` 的 `item_at`）：按目标
/// `receive` 的书写顺序，取第一个没被这条 jump 的实参占住的槽位。三个条件都出自那份
/// 发射代码本身，不是另定的口径：
/// - `kind == And`：只有 and 走集合派生；
/// - `targets.len() == 1`：多目标时 `from_tuple = true`，元素被打包、不进任何形参位
///   （契约期另有 RSC-E051 拦那种写法）；
/// - 还存在没被占的槽位：键全被显式实参供给时元素没地方去（RSC-E042 的那一支）。
///
/// 合法程序这里**恰好**只剩一个空槽（`contracts.rs::check_and_arity` 两个方向都拦），
/// 所以"第一个"与生成器取的是同一个位置，不是多认了一种形状。
fn over_item_slot<'a>(program: &Program, j: &'a JumpStmt) -> Option<(&'a Ident, String)> {
    if j.kind != JumpKind::And || j.over.is_none() || j.targets.len() != 1 {
        return None;
    }
    let target = &j.targets[0];
    let tc = program.cell(target)?;
    let filled: std::collections::HashSet<String> = j
        .args
        .iter()
        .map(|a| a.effective_key())
        .filter(|k| !k.is_empty())
        .collect();
    let key = tc.receive.keys.iter().find(|k| !filled.contains(&k.name))?;
    Some((target, key.name.clone()))
}

/// over 元素的类型：把集合表达式的推导结果剥一层壳（`docs/05` P1-26）。
///
/// 两条收窄都是 D2「绝不猜」的直接推论，不是省事的近似：
/// - **只认 `Vec<T>` 文本**：`resolve_in` 能给出的集合类型只有这一种形状
///   （带注解的 `let items: Vec<T>` / `vec![..]` 构造器 / 上游入边就是 `Vec<T>`）。
///   注解缺失的 `let items = (1..=3i64).collect();`、`&Vec<T>`、`std::vec::Vec<T>`
///   认不出来 ⇒ 照旧落到"要求注解"那一支，用户补一行注解仍然编得过。
/// - **`|> map(…)` / `|> flat_map(…)` 在场时不推**：这两个算子会换掉元素类型，而闭包的
///   返回类型在这张表里没有来源。`filter` / `take` / `skip` 是类型保持的适配器
///   （`Iterator::filter` 的谓词收 `&Item`，`Item` 不变），所以它们不影响这一格。
fn over_element_type(
    env: &TypeEnv,
    src: &CellDef,
    j: &JumpStmt,
    scope: &Scope,
) -> Option<Resolve> {
    let over = j.over.as_ref()?;
    if over.ops.iter().any(|op| matches!(op, OverOp::Map(_) | OverOp::FlatMap(_))) {
        return None;
    }
    // 集合表达式与那条 `jump` 写在同一处 ⇒ 用同一个引用点。
    let coll = env.resolve_in_f(src, &over.collection.text, scope)?;
    let elem = vec_element_type(coll.ty())?;
    // 剥壳不改变权威性：`Vec<…>` 那一层由注解 / 构造器写明，`T` 是不是权威由里层决定。
    Some(match coll {
        Resolve::Exact(_) => Resolve::Exact(elem),
        Resolve::Approx(_) => Resolve::Approx(elem),
    })
}

/// `Vec<T>` → `T` 的原文；整段不是**一个** `Vec<…>` 就返回 `None`。
fn vec_element_type(t: &str) -> Option<String> {
    let body = t.trim().strip_prefix("Vec<")?.strip_suffix('>')?;
    // 收尾那个 `>` 必须正好关掉开头这一个：中途深度归零说明它后面还有别的文本
    // （`Vec<i64> + Vec<i64>`），把那种文本剥壳等于凭空造一个类型。
    let mut depth = 1i32;
    for ch in body.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return None;
        }
    }
    let inner = body.trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

/// 解析多包 receive 键的类型。
///
/// 先建立 `group -> 派生目标 Cell` 映射（来自 `jump and <t> ... group <g>`），
/// 再对每个 `g.Wn.KEY` 键，去目标 Cell 的 `exit go with` 里找 `KEY` 的实参并推导类型。
fn multi_pkg_types(program: &Program, env: &TypeEnv) -> Vec<((Ident, Ident), Resolve)> {
    let mut groups: HashMap<Ident, Ident> = HashMap::new();
    for c in program.cells() {
        // 只要 `jump` 本身（组名 → 目标 Cell），不看引用点。
        for (j, _) in cell_jumps_scoped(c) {
            if j.kind != JumpKind::And {
                continue;
            }
            if let (Some(g), Some(t)) = (j.group.clone(), j.targets.first().cloned()) {
                groups.insert(g, t);
            }
        }
    }

    let mut out = Vec::new();
    for c in program.cells() {
        for key in &c.receive.keys {
            let Some(pkg) = key.pkg.as_deref() else { continue };
            let mut it = pkg.split('.');
            let Some(g) = it.next() else { continue };
            // 槽位段必须是 `W<n>`（§9.4 / D5 静态枚举）。
            if it.next().and_then(|w| w.strip_prefix('W')).is_none() {
                continue;
            }
            let Some(target) = groups.get(g) else { continue };
            let Some(tc) = program.cell(target) else { continue };
            if let Some(ty) = exit_key_type(tc, &key.name, env) {
                out.push(((c.name.clone(), key.name.clone()), ty));
            }
        }
    }
    out
}

/// Cell 的 `exit go with` 中，键 `key` 的实参类型。
///
/// 扫描面与引用点都出自 [`cell_exit_args`]（顶层与块里那条 `exit`，各带自己那一处）：源文本
/// 顺序里第一条给出这个键的 `exit` 算数，与 `collect_outputs` 取字段类型用的是同一张表同一条
/// "第一条命中"口径 ⇒ 两处对同一个键必然给出同一个类型。
fn exit_key_type(cell: &CellDef, key: &str, env: &TypeEnv) -> Option<Resolve> {
    for (args, scope) in cell_exit_args(cell) {
        for a in args {
            if a.effective_key() == key {
                return env.resolve_in_f(cell, &a.expr.text, &scope);
            }
        }
    }
    None
}

// ---------------------------------------------------- 入边类型冲突（P1-28 ⇒ RSC-E054）

/// 一条入边交出来的类型**证据**：谁写的、写在哪儿、推出什么、这个结论权威不权威。
#[derive(Clone, Debug)]
pub struct TypeEdge {
    /// 这一侧推出的 Rust 类型文本（原样保留；**比较**用 [`norm_ty`]，展示用原文）。
    pub ty: String,
    /// 写出这条边的源 Cell。
    pub src_cell: Ident,
    /// 实参（over 那一支是集合表达式）在 DSL 源文本里的位置。
    pub span: Span,
    /// 同上的原文，用于在诊断里点名"哪一段表达式"。
    pub expr: String,
    /// `true` = 这一侧是 `jump and … over` 的元素槽位（§7.1），不是显式 `-> key` 实参。
    pub via_over: bool,
    /// 类型文本是不是权威的（[`Resolve::Exact`]）。近似值不作为"程序自相矛盾"的证据。
    pub exact: bool,
}

impl TypeEdge {
    /// 诊断里的出身描述：``cell main @ 8:10 的实参 `v` `` / ``cell main @ 8:28 的 over 集合 `xs` ``。
    pub fn origin(&self) -> String {
        // over 那一支前面留一个空格：`的over` 这种中英紧贴读起来像漏字。
        let what = if self.via_over { " over 集合" } else { "实参" };
        format!(
            "cell {} @ {}:{} 的{what} `{}`",
            self.src_cell,
            self.span.line,
            self.span.col,
            self.expr.trim()
        )
    }
}

/// 一个**无注解**的 receive 键从不同入边收到了互相矛盾的类型。
///
/// 为什么这件事必须在 check 层就拦下来（`docs/05` P1-28）：S2 的签名只能写一个类型，
/// 而 [`TypeEnv::build`] 的口径是"第一条推得出的边签下槽位、后来者不覆盖"
/// （换谁赢都由扫描顺序决定，那才是真的不确定）。改前这类程序一路走到 rustc 才炸
/// `error[E0308]: mismatched types`，位置报在**生成文件**里，用户看不到自己那条边。
#[derive(Clone, Debug)]
pub struct ReceiveTypeConflict {
    /// 目标 Cell（= 声明这个 receive 键的那一个）。
    pub cell: Ident,
    /// 键名（`receive(k)` 的 `k`，不是别名）。
    pub key: Ident,
    /// 别名：没写 `as` 时等于键名（§3.4.1 规则 2）。
    pub alias: Ident,
    /// 生成物签名**实际采用**的那一侧（= `TypeEnv` 里这个键的值）。
    pub winner: TypeEdge,
    /// 与 [`Self::winner`] 类型不同的各侧（源文本顺序）。诊断报在 `others[0]` 那一处。
    pub others: Vec<TypeEdge>,
}

impl ReceiveTypeConflict {
    /// 参与矛盾的类型文本，按首次出现顺序去重（原文，不归一）。
    pub fn distinct_types(&self) -> Vec<&str> {
        let mut out: Vec<&str> = vec![self.winner.ty.as_str()];
        for e in &self.others {
            let n = norm_ty(e.ty.as_str());
            if !out.iter().any(|t| norm_ty(t) == n) {
                out.push(e.ty.as_str());
            }
        }
        out
    }
}

/// 类型文本的比较口径：去掉全部空白，并剥掉紧跟在 `&` 后面的生命周期段。
///
/// 两条都是"同一个类型可以有两种写法"，不是放宽判据：
/// - 空白：`Vec< i64 >` 与 `Vec<i64>` 在 Rust 里逐字同义（注解由用户手写，空格随意）；
/// - 生命周期：`&'static str` 能缩到任意 `&'a str`（协变），所以 `jump w go with("s" -> k)`
///   与另一条推出 `&str` 的边在 rustc 眼里**不**矛盾。少剥这一层就会把合法程序判成 P1-28。
fn norm_ty(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '\'' && out.ends_with('&') {
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

impl TypeEnv {
    /// 全程序的入边类型冲突（`docs/05` P1-28 ⇒ `RSC-E054`）。
    ///
    /// 扫描面与 [`TypeEnv::build`] 的入边那一支**同一份代码**（[`Self::in_edges`] 走的是
    /// 同一个 `cell_jumps_scoped` + 同一个 `over_item_slot`），所以"哪条边算数"不会在
    /// 两个消费方之间走歪。四道闸门（P1-28 条目点名的反例面）：
    /// - ① 类型相同不报（按 [`norm_ty`] 比）；
    /// - ② 写了注解的键由注解定音（D2 规则 1），入边说什么都不算矛盾；
    /// - ③ `jump loop` 按位置刷新**本 Cell** 形参（§9.2），不跨 Cell ⇒ 不是入边；
    /// - ④ 多包键 `g1.W1.A` 的类型来自兄弟实例的输出契约（S4 late binding），另有
    ///   [`multi_pkg_types`] 一条来源 ⇒ 不拖进这张表。
    ///
    /// 另有一条**可靠性**闸门不在 P1-28 条目里、是这一批自己加的：近似证据
    /// （[`Resolve::Approx`]，本模块只有 [`operator_type`] 一处）一律不参与判定。
    /// 理由见 [`Resolve`] 的文档：拿一条按运算符猜出来的 `i64` 去指控程序自相矛盾，
    /// 会把 `items.len()` 与 `a.len() + b.len()` 这种两侧真类型都是 `usize` 的合法程序挡在门外。
    pub fn receive_type_conflicts(&self, program: &Program) -> Vec<ReceiveTypeConflict> {
        let mut out = Vec::new();
        for cell in program.cells() {
            for (i, key) in cell.receive.keys.iter().enumerate() {
                if key.ty.is_some() || key.pkg.is_some() {
                    continue; // 闸门 ② / 闸门 ④
                }
                let sides: Vec<TypeEdge> =
                    self.in_edges(program, cell, &key.name).into_iter().filter(|e| e.exact).collect();
                if sides.is_empty() {
                    continue;
                }
                // `winner` = 生成物签名真的采用的那一侧：先按 `TypeEnv` 里存下来的值认，
                // 认不出（那个键的值来自近似规则或多包来源）才退回"源文本顺序第一条"。
                // 不能一律用第一条：不动点迭代里靠后轮次才推得出的边，可能比第一条更早占住槽位。
                let declared = self.declared_type(&cell.name, &key.name).map(norm_ty);
                let win_at = declared
                    .as_ref()
                    .and_then(|d| sides.iter().position(|e| &norm_ty(&e.ty) == d))
                    .unwrap_or(0);
                let win_ty = norm_ty(&sides[win_at].ty);
                let others: Vec<TypeEdge> =
                    sides.iter().filter(|e| norm_ty(&e.ty) != win_ty).cloned().collect();
                if others.is_empty() {
                    continue; // 闸门 ①
                }
                let alias =
                    cell.receive.aliases.get(i).cloned().unwrap_or_else(|| key.name.clone());
                out.push(ReceiveTypeConflict {
                    cell: cell.name.clone(),
                    key: key.name.clone(),
                    alias,
                    winner: sides[win_at].clone(),
                    others,
                });
            }
        }
        out
    }

    /// 目标 Cell 的 receive 键 `key` 收到的**全部**入边证据（源文本顺序；推不出的边不在里面 ——
    /// 那一格归 codegen 的"无法确定类型"分支管，不是矛盾）。
    fn in_edges(&self, program: &Program, target: &CellDef, key: &str) -> Vec<TypeEdge> {
        let mut out = Vec::new();
        for src in program.cells() {
            for (j, scope) in cell_jumps_scoped(src) {
                if j.kind == JumpKind::Loop {
                    continue; // 闸门 ③
                }
                if !j.targets.iter().any(|t| t == &target.name) {
                    continue;
                }
                for arg in &j.args {
                    if arg.effective_key() != key {
                        continue;
                    }
                    if let Some(r) = self.resolve_in_f(src, &arg.expr.text, &scope) {
                        out.push(TypeEdge {
                            ty: r.ty().to_string(),
                            src_cell: src.name.clone(),
                            span: arg.span,
                            expr: arg.expr.text.trim().to_string(),
                            via_over: false,
                            exact: r.is_exact(),
                        });
                    }
                }
                // over 元素槽位（§7.1）：落位规则由 [`over_item_slot`] 与生成器同源给出。
                if let (Some((t, slot)), Some(over)) =
                    (over_item_slot(program, j), j.over.as_ref())
                {
                    if t == &target.name && slot == key {
                        if let Some(r) = over_element_type(self, src, j, &scope) {
                            out.push(TypeEdge {
                                ty: r.ty().to_string(),
                                src_cell: src.name.clone(),
                                span: over.collection.span,
                                expr: over.collection.text.trim().to_string(),
                                via_over: true,
                                exact: r.is_exact(),
                            });
                        }
                    }
                }
            }
        }
        out
    }
}

// ---------------------------------------------------- extern rust fn 签名（D2 规则 4）

/// `t` 是否是一次「函数调用」形状的表达式；是则返回被调函数名。
///
/// 只认 `<标识符>(..)` 且**参数表的闭括号就是文本末尾**：`f(a).len()`、`f(a) + 1`
/// 是更大的表达式，本规则不适用（那里类型由外层规则决定，不该由 `f` 的签名代言）。
fn call_target(t: &str) -> Option<&str> {
    let open = t.find('(')?;
    let name = t[..open].trim();
    if !rscel_parser::ast::is_plain_ident(name) {
        return None; // `Arc::new(..)` / `x.f(..)` / `f::<T>(..)` 之类
    }
    let rest = &t[open..];
    let mut depth = 0i32;
    for (idx, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return if idx + 1 == rest.len() { Some(name) } else { None };
                }
            }
            _ => {}
        }
    }
    None
}

/// 引用点那一层的可见片段里，`name` 的返回类型（D2 规则 4 的**位置**裁决）。
///
/// 逐片段扫、**第一个提到 `name` 的片段定案**：链是按查找优先级排的（最内层在前、同层靠后在前），
/// 所以"第一个"就是 Rust 词法作用域下真正生效的那一个声明 —— 块内 `fn` 遮蔽 Cell 顶层与程序顶层
/// 的同名 item（`docs/05` P1-27 ② (c) 的裁定值：算**遮蔽**不算歧义，依据是 `docs/02` §12.1 规则 4
/// 那句「Cell 内的声明遮蔽顶层同名 item」，块内是同一把尺子的再下一层）。
///
/// 与 `let` 那一支（[`visible_let`]）共用同一条链、但各写一个查找：`let` 要连注解与右值一起交出去，
/// 这里只要一个返回类型。链是同一份 ⇒ "哪一层算数"的判据只有一处，不会在两个消费方之间走歪。
///
/// 单个片段**内部**同名而返回类型不同仍记 `Ambiguous`：那是同一层里的两个 `fn` 声明，生成物里它们
/// 会落进同一个函数体 ⇒ rustc 自己就 E0428 拒掉，这里照旧不猜。
fn fn_return_in(visible: &[&str], name: &str) -> Option<ExternRet> {
    for text in visible {
        let mut one = HashMap::new();
        collect_fn_returns(text, &mut one);
        if let Some(ret) = one.remove(name) {
            return Some(ret);
        }
    }
    None
}

/// Cell **顶层**文本里声明的 fn 返回类型（`Stmt::RawRust` 与 Cell 内 `extern rust{}` 块）。
///
/// 这一级**不看位置**（[`fn_return_in`] 才看）：Rust 的 item 在函数体里是提升的，写在引用点之后
/// 的 `fn` 照样可见，而链上只带引用点之前的片段 ⇒ 位置那一级答不出时回落到这里（样例 `s36`）。
/// 块内的声明不在 `cell.body` 顶层，所以这一级也**不会**把块内 `fn` 漏给块外的引用点（样例 `s38`）。
///
/// 每次推导重扫而不缓存：Cell 体内的声明极少，而缓存要再造一张与 `declared`
/// 平行、还得随 `resolve_in` 的 `cell` 参数变化的表 —— 那张表本身才是错误来源。
fn cell_fn_returns(cell: &CellDef) -> HashMap<String, ExternRet> {
    let mut out = HashMap::new();
    for stmt in &cell.body {
        let text = match stmt {
            Stmt::RawRust(r) => &r.text,
            Stmt::ExternRustBlock { body, .. } => &body.text,
            _ => continue,
        };
        collect_fn_returns(text, &mut out);
    }
    out
}

/// 登记一条 fn 签名；同名而返回类型不同 → 记为歧义，此后该名字一律不采纳。
fn record_fn_return(map: &mut HashMap<String, ExternRet>, name: String, ret: String) {
    let clash = matches!(map.get(&name), Some(ExternRet::Known(existing)) if *existing != ret);
    if clash || !map.contains_key(&name) {
        map.insert(name, if clash { ExternRet::Ambiguous } else { ExternRet::Known(ret) });
    }
}

/// 词法级扫描 `fn <name>(<params>) [-> <ret>]` 声明并登记返回类型。
///
/// 为什么不用完整 Rust 解析：这里只需要「用户自己写在签名上的返回类型」这一条事实，
/// 而本项目零外部依赖（不能拉 `syn`）。**认不出就什么都不登记**，调用点回落到
/// "要求注解"——宁可多问一句，绝不猜类型（D2）。
///
/// 返回类型进推导表后即使偶有偏差也不会静默改语义：它同时被写进 `fn` 形参/字段声明
/// 与实参赋值两处，Rust 没有隐式数值转换，错了必然编译不过。
fn collect_fn_returns(text: &str, out: &mut HashMap<String, ExternRet>) {
    let chars: Vec<char> = scrub_rust_text(text).chars().collect();
    let n = chars.len();
    let mut i = 0;
    while i + 1 < n {
        let is_kw = chars[i] == 'f'
            && chars[i + 1] == 'n'
            && (i == 0 || !is_ident_char(chars[i - 1]))
            && !chars.get(i + 2).is_some_and(|c| is_ident_char(*c));
        if !is_kw {
            i += 1;
            continue;
        }
        match parse_fn_sig(&chars, i + 2) {
            Some((name, ret, resume_at)) => {
                record_fn_return(out, name, ret);
                // 从参数表之后继续：函数体内的嵌套 `fn` 也是合法 Rust 声明。
                i = resume_at;
            }
            None => i += 2,
        }
    }
}

/// 从 `fn` 关键字之后解析签名，返回 `(名字, 返回类型, 参数表之后的下标)`。
fn parse_fn_sig(chars: &[char], from: usize) -> Option<(String, String, usize)> {
    let n = chars.len();
    let mut j = skip_ws(chars, from);
    let name_start = j;
    while j < n && is_ident_char(chars[j]) {
        j += 1;
    }
    if j == name_start {
        return None; // `fn(` / `fn (`：不是我们认识的声明形状
    }
    let name: String = chars[name_start..j].iter().collect();
    j = skip_ws(chars, j);
    // 带泛型参数列表的签名（`fn f<T>(..)`）不解析：`<` 的配平要懂 Rust 语法才靠得住。
    if j >= n || chars[j] == '<' || chars[j] != '(' {
        return None;
    }
    let after_params = close_paren(chars, j)?;
    let k = skip_ws(chars, after_params);
    let arrow = k + 1 < n && chars[k] == '-' && chars[k + 1] == '>';
    if !arrow {
        // 没有 `->` 就是返回 `()` —— 这是签名的事实，不是猜测。
        return Some((name, String::from("()"), after_params));
    }
    let ty_start = skip_ws(chars, k + 2);
    let ty_end = ret_type_end(chars, ty_start);
    let ty: String = chars[ty_start..ty_end].iter().collect::<String>().trim().to_string();
    if ty.is_empty() {
        return None; // `-> {` 之类的畸形写法
    }
    Some((name, ty, after_params))
}

/// 返回 `open` 处那对圆括号闭合之后的下标。
fn close_paren(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (k, c) in chars.iter().enumerate().skip(open) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// 返回类型文本的结束下标：到**括号深度 0** 上的 `{` 或 `;` 为止。
///
/// 深度判定只看圆/方括号：`-> Box<dyn Fn(i32) -> i64>` 里那个 `->` 的 `>` 不能把
/// 我们带偏，而返回类型里不可能出现未配平的 `{`。
fn ret_type_end(chars: &[char], from: usize) -> usize {
    let mut depth = 0i32;
    for (k, c) in chars.iter().enumerate().skip(from) {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' | ';' if depth == 0 => return k,
            _ => {}
        }
    }
    chars.len()
}

fn skip_ws(chars: &[char], mut j: usize) -> usize {
    while chars.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    j
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// 把注释与字符串/字符字面量的**内容**抹成空格（换行与引号本身保留）。
///
/// 为什么必须先抹：扫描是词法级的，`// fn f() -> i64` 这样的注释、
/// `let tip = "fn g(x) -> i32";` 这样的字符串都会被当成声明抓走。
/// 注释里的类型是假的，采纳它等于猜类型 —— 违反 D2。
/// 已知不覆盖的形状（`r#".."#` 原始串里的 `fn` 文本、`'\u{..}'`）只会**漏登记**
/// 一条声明，代价是回落成"要求注解"，不会给出错误类型。
fn scrub_rust_text(text: &str) -> String {
    let cs: Vec<char> = text.chars().collect();
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            '/' if cs.get(i + 1) == Some(&'/') => {
                while i < cs.len() && cs[i] != '\n' {
                    out.push(' ');
                    i += 1;
                }
            }
            '/' if cs.get(i + 1) == Some(&'*') => {
                let mut depth = 1usize;
                out.push_str("  ");
                i += 2;
                while i < cs.len() {
                    if cs[i] == '/' && cs.get(i + 1) == Some(&'*') {
                        depth += 1;
                        out.push_str("  ");
                        i += 2;
                    } else if cs[i] == '*' && cs.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        out.push_str("  ");
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        out.push(blank(cs[i]));
                        i += 1;
                    }
                }
            }
            '"' => {
                out.push('"');
                i += 1;
                while i < cs.len() {
                    if cs[i] == '\\' {
                        out.push(' ');
                        i += 1;
                        if i < cs.len() {
                            out.push(blank(cs[i]));
                            i += 1;
                        }
                        continue;
                    }
                    if cs[i] == '"' {
                        out.push('"');
                        i += 1;
                        break;
                    }
                    out.push(blank(cs[i]));
                    i += 1;
                }
            }
            '\'' => {
                // 区分字符字面量与生命周期标注：`'x'` / `'\n'` 在两三格内闭合；
                // `&'a str` 的 `'` 后面是标识符而不是引号，必须**原样保留**，
                // 否则会把整段文本吃进"字面量"里，白白漏掉后面的真声明。
                let esc = cs.get(i + 1) == Some(&'\\');
                let is_char_lit =
                    if esc { cs.get(i + 3) == Some(&'\'') } else { cs.get(i + 2) == Some(&'\'') };
                out.push('\'');
                i += 1;
                if !is_char_lit {
                    continue;
                }
                let body = if esc { 2 } else { 1 };
                for _ in 0..body {
                    if i < cs.len() {
                        out.push(' ');
                        i += 1;
                    }
                }
                if i < cs.len() && cs[i] == '\'' {
                    out.push('\'');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

// ---------------------------------------------------------------- 字面量判定

/// 去掉最外层成对括号。
fn strip_outer_parens(t: &str) -> Option<&str> {
    if !t.starts_with('(') || !t.ends_with(')') {
        return None;
    }
    let inner = &t[1..t.len() - 1];
    // 括号必须真正配对（`(a) + (b)` 的首尾括号不配对）。
    let mut depth = 0i32;
    for ch in inner.chars() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return None;
                }
            }
            _ => {}
        }
    }
    if depth == 0 {
        Some(inner.trim())
    } else {
        None
    }
}

/// 字面量类型后缀：`5i64` → `i64`、`0.5f64` → `f64`。
///
/// 注意 `5i64` 在 Rust 里是**单个 token**，不能靠"非字母数字分界"切分
/// （那样 `5i64` 找不到边界），只能从已知数值类型名后缀匹配。
fn literal_suffix_type(t: &str) -> Option<String> {
    const NUMERIC: [&str; 14] = [
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize",
        "f32", "f64",
    ];
    // 长的后缀优先匹配（`i32` 与 `i8` 无歧义，但保持确定顺序更稳）。
    let mut best: Option<&str> = None;
    for ty in NUMERIC {
        if let Some(head) = t.strip_suffix(ty) {
            if head.is_empty() || !head.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '_') {
                continue;
            }
            if best.map_or(true, |b| b.len() < ty.len()) {
                best = Some(ty);
            }
        }
    }
    best.map(str::to_string)
}

/// 是否是一个可识别的 Rust 原始类型名。
fn is_rust_type_name(s: &str) -> bool {
    matches!(
        s,
        "i8" | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "f32"
            | "f64"
            | "bool"
            | "char"
            | "String"
            | "Str"
    )
}

/// 字面量 → 类型。含字符串/`bool`/整数/浮点。
fn literal_type(t: &str) -> Option<String> {
    if t == "true" || t == "false" {
        return Some("bool".into());
    }
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        return Some("&'static str".into());
    }
    // 整数：允许 `0x` / `0b` / `0o` 前缀与 `_` 分隔。
    let digits = t.replace('_', "");
    let is_radix = digits.starts_with("0x") || digits.starts_with("0b") || digits.starts_with("0o");
    let body = if is_radix { &digits[2..] } else { &digits[..] };
    if !body.is_empty()
        && body.chars().all(|c| c.is_ascii_digit() || (is_radix && c.is_ascii_alphanumeric()))
        && body.chars().any(|c| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Some("i64".into());
    }
    // 浮点：`1.5` / `0.5e3`
    if t.contains('.') && t.chars().any(|c| c.is_ascii_digit()) {
        let core: String = t.chars().filter(|c| *c != '_').collect();
        let core = core.split('e').next().unwrap_or(&core).split('E').next().unwrap_or(&core);
        if core.chars().all(|c| c.is_ascii_digit() || c == '.') && core.contains('.') {
            return Some("f64".into());
        }
    }
    None
}

/// `f(<args>)` 形式里，`f` 全名等于 `name` 时返回参数列表原文。
fn wrapper_call<'a>(t: &'a str, name: &str) -> Option<&'a str> {
    let rest = t.strip_prefix(name)?;
    let rest = rest.trim_start();
    let inner = rest.strip_prefix('(')?.strip_suffix(')')?;
    Some(inner)
}

/// `vec![a, b, c]` → `["a", "b", "c"]`（顶层逗号切分，忽略括号内的逗号）。
fn slice_literal(t: &str) -> Option<Vec<String>> {
    let inner = t.strip_prefix("vec![").and_then(|r| r.strip_suffix(']'))?;
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in inner.chars() {
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                cur.push(ch);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                cur.push(ch);
            }
            ',' if depth == 0 => {
                parts.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur.trim().to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

/// 运算符表达式 → 类型。比较类 → bool，算术类 → i64。
fn operator_type(t: &str) -> Option<&'static str> {
    // 泛型类型引用（`Vec<i64>` / `HashMap<K, V>`）里的尖括号不是比较运算符。
    let is_type_ref = looks_like_type_ref(t);
    if !is_type_ref {
        for op in ["==", "!=", ">=", "<=", "&&", "||"] {
            if t.contains(op) {
                return Some("bool");
            }
        }
        if t.contains('<') || t.contains('>') {
            return Some("bool");
        }
    }
    if t.contains('*') || t.contains('/') || t.contains('%') {
        return Some("i64");
    }
    if t.contains('-') || t.contains('+') {
        return Some("i64");
    }
    None
}

/// 文本是否是一个**类型引用**而非值表达式：以 `>` 收尾，且紧邻 `<`/`>` 的 token 大写开头。
///
/// 用于把 `Vec<i64>`（类型）与 `a < b`（比较）区分开——两者都含尖括号。
///
/// 两个判据各挡一种误伤：
/// - **只看紧邻括号的 token**，不看整段前缀：`unknown_fn() as Vec<i64>` 的前缀含括号和
///   空格，按整段判定会被认成"比较表达式"而推出 `bool`。那是一个凭空猜出来的类型
///   （违反 D2），会把用户用来消歧的 `as` 变成更难懂的 rustc 类型错误。
/// - **必须以 `>` 收尾**：泛型引用的收尾就是 `>`，而比较表达式的右侧是个值
///   （`MAX > n`、`n < LIMIT` 的大写 token 是常量名，不是类型）。少了这条，
///   全大写常量在左的比较会从 `bool` 退化成"推不出"。
fn looks_like_type_ref(t: &str) -> bool {
    let Some(pos) = t.find(['<', '>']) else { return false };
    if !t.trim_end().ends_with('>') {
        return false;
    }
    let token: String = t[..pos]
        .trim_end()
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    token.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}
// ------------------------------------------------ `let` 绑定（规则 1 与规则 6 的共同来源）

/// 一条 `let` 绑定在源文本里写下的两件事：注解（规则 1）与右值（规则 6）。
///
/// 为什么合成一个结构体：这两条规则争的**从来不是同一个问题**。改前它们是两次独立查找
/// （`find_let_annotation` 全局先于 `find_let_rhs`），于是"哪一条绑定算数"被"哪一类来源优先"
/// 抢答了 —— 外层那条带注解的绑定会顶替引用点真正取用的内层无注解绑定。位置裁完再谈来源，
/// 两步就必须合成一步（`docs/05` P1-27 ② (a)）。
#[derive(Clone, Debug, PartialEq, Eq)]
struct LetBinding {
    /// `let [mut] <name>: <T> = …` 里的 `<T>`；没写注解就是 `None`，此时由 `rhs` 递归给类型。
    annotation: Option<String>,
    /// `=` 之后那一段（去掉尾随 `;`）。绑定的定义就要求有它，所以不是 `Option`。
    rhs: String,
}

/// 在引用点 `visible` 上找 `name` 那一个**位置正确**的 `let` 绑定。
///
/// 返回 `(绑定, 它在链上的下标)`：下标是给右值递归截链用的（[`TypeEnv::resolve`] 的 7.5 步
/// 拿 `&visible[at..]` 继续推，等于"站在那条 `let` 自己那一处再问一次"）。
/// 链已按优先级排好 ⇒ 第一个命中的片段就是生效的那一层；片段内部再取**最后一次**绑定。
fn visible_let(visible: &[&str], name: &str) -> Option<(LetBinding, usize)> {
    visible.iter().enumerate().find_map(|(at, text)| last_let_in(text, name).map(|b| (b, at)))
}

/// 一段透传文本里 `name` 的**最后一次** `let` 绑定。
///
/// 覆盖三种声明形式：`let x = ..;`、`let mut x = ..;`、`let x: T = ..;`。没有 `=` 的纯声明
/// （`let x: T;`）不算绑定。名字边界靠"取完整标识符再比对"校验——`let xy: T` 不会误配到 `let x`。
/// 注解段里 `: ==` 那种畸形写法不算注解（比较运算符），与改前同一口径。
///
/// 为什么取**最后**一次：同一段文本里的语句按源文本顺序排，而 Rust 里同一层靠后的 `let`
/// 遮蔽靠前的 ⇒ `let v = 7i64; let v = "s".to_string();` 之后那个 `v` 是 `String`。改前那两把
/// 尺子各取**第一**次命中，于是这一格签出 `i64`、实参是 `String`，撞 rustc E0308
/// （样例 `s25` 顶层那一份、`s26` 块内那一份，改前都退 2、改后都退 0）。
fn last_let_in(text: &str, name: &str) -> Option<LetBinding> {
    let mut found = None;
    for line in text.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("let ") else { continue };
        let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
        let ident: String =
            rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        if ident != name {
            continue;
        }
        let after = rest[ident.len()..].trim_start();
        // 可选的 `: <T>` 注解段。
        let (annotation, tail) = match after.strip_prefix(':') {
            Some(ac) => {
                let Some(eq) = ac.find('=') else { continue }; // 只有注解没有赋值 → 不是绑定
                if ac[eq + 1..].starts_with('=') {
                    continue; // `: ==` 不是注解
                }
                let ty = ac[..eq].trim();
                if ty.is_empty() {
                    continue;
                }
                (Some(ty.to_string()), &ac[eq..])
            }
            None => (None, after),
        };
        let Some(rhs) = tail.strip_prefix('=') else { continue };
        if rhs.starts_with('=') {
            continue; // `==` 不是赋值
        }
        let rhs = rhs.trim().trim_end_matches(';').trim();
        if rhs.is_empty() {
            continue;
        }
        found = Some(LetBinding { annotation, rhs: rhs.to_string() });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(name: &str, src: &str) -> CellDef {
        let out = rscel_parser::parse_program(src, 0);
        assert!(!out.has_errors(), "解析失败: {:#?}", out.diagnostics);
        out.program.cell(name).expect("cell 存在").clone()
    }

    /// 单元测试里的**引用点**：Cell 末尾那一处（顶层那些透传片段全看得见，靠后的优先）。
    ///
    /// 生产代码里每个引用点都带自己的位置（`cell_jumps_scoped` / `cell_exit_args` 给的），
    /// 而下面这一族测的是"给定一份可见链，规则 1–7 的答案是什么"⇒ 统一取这一处。
    /// 构造走的是 `visible_text` 那把尺子（与 `walk_stmts` 同源），不是测试里另写一份判据。
    fn at_end(cell: &CellDef) -> Scope<'_> {
        let mut chain: Vec<&str> = Vec::new();
        for stmt in &cell.body {
            if let Some(text) = visible_text(stmt) {
                chain.insert(0, text);
            }
        }
        Scope { texts: chain }
    }

    #[test]
    fn annotation_wins_over_propagation() {
        let src = r#"
cell a;
receive(x: String);
exit go with();

cell b;
receive(y);
jump a go with(42 -> x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("a", "x"), Some("String"));
    }

    #[test]
    fn type_propagates_from_incoming_edge() {
        let src = r#"
cell a;
receive(x);
exit go with();

cell b;
receive(y);
jump a go with(42 -> x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("a", "x"), Some("i64"));
    }

    #[test]
    fn type_propagates_through_two_hops() {
        // a 的 x 无注解，值来自 b 的 y（也无注解），b 的 y 来自 c 的 42。
        let src = r#"
cell a;
receive(x);
exit go with();

cell b;
receive(y);
jump a go with(y -> x);
exit go with();

cell c;
receive();
jump b go with(42 -> y);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("b", "y"), Some("i64"));
        assert_eq!(env.declared_type("a", "x"), Some("i64"));
    }

    /// `docs/05` P1-23 的**对照组**：那条 `jump` 写在顶层时，`w` 的无注解键 `x` 推得出 `i64`。
    /// 与下面那一格配对写 —— 只留块那一格会被"顶层本来就能过"顶掉，看不出本批动的是哪一处。
    #[test]
    fn inbound_arg_type_propagates_from_a_top_level_jump() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-23：同一条入边实参写在 §3.5.2 块语句**里** ⇒ 改前这张表是空的，
    /// `collect_type_errors` 落到 D2 那句"推不出就要求注解"（实测 `build` 退 **2** 报
    /// `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`）。
    /// gen 对块语句是递归发射的（`emit_rust_block` → `emit_stmt` → `emit_jump`），块里那条
    /// `jump` 真会发一次跨 Cell 调用 ⇒ 与 P1-20 那句裁定同一判据：这不是"另一种语义"，
    /// 是那张表漏了一层扫描。
    #[test]
    fn inbound_arg_type_propagates_from_a_jump_inside_a_block() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { jump w go with(7i64 -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            Some("i64"),
            "块里那条 jump 的实参也是 w.x 的一条入边"
        );
    }

    /// `docs/05` P1-23：`cell_jumps` 是**递归**的 ⇒ 两层块里那条 `jump` 也算入边
    /// （样例 `target/scratch/batch-p123/s04_nested_block.rscel`：改前 退 2 / 改后 退 0）。
    /// 单独一条而不是并入上面那格：只测一层时，"扫描写成两遍各看一层"这种改法也能过。
    #[test]
    fn inbound_arg_type_propagates_from_a_jump_in_a_nested_block() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { if n > 1 { jump w go with(7i64 -> x); } }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-23：块里那条入边参与的是**不动点传播**，不只是一轮直读 ——
    /// main 块里喂 `b.y`，b 顶层再 `jump a go with(y -> x)` ⇒ `a.x` 也得推出 `i64`
    /// （样例 `s08_two_hops_one_in_block.rscel`：改前 退 2 / 改后 跑出 `a got= 7`）。
    /// 这一格钉的是"扩了扫描面之后传播仍然会接力"，改成一趟扫完就断。
    #[test]
    fn inbound_arg_propagation_still_chains_through_a_block_edge() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { jump b go with(7i64 -> y); }
exit go with();

cell b;
receive(y);
jump a go with(y -> x);

cell a;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("b", "y"), Some("i64"));
        assert_eq!(env.declared_type("a", "x"), Some("i64"), "两跳要能接力");
    }

    /// `docs/05` P1-23 的**反面闸门**：`jump loop` 不是跨 Cell 入边（§9.2 按位置刷新本 Cell
    /// 形参），这条身份在扫描面扩大之后必须不变 —— 块里那条 `jump loop` 写的是
    /// `99i64 -> x, "s" -> y`，`y` 除了它就再无出处，所以 `declared_type("w","y")` 必须仍是
    /// `None`（落到 D2"要求注解"那一支）。摘掉 `kind == Loop` 那一行跳过，这一格立刻红。
    #[test]
    fn block_scoped_jump_loop_still_does_not_propagate() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { jump w go with(7i64 -> x); }
exit go with();

cell w;
receive(x, y);
let c = 1i64;
if c > 0 { jump loop w go with(99i64 -> x, "s" -> y); }
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
        assert_eq!(
            env.declared_type("w", "y"),
            None,
            "块里的 jump loop 也是原地刷新，不是 w.y 的入边"
        );
    }

    /// `docs/05` P1-26 的**对照组**：`jump and w over items` 写在顶层时，over 元素就是
    /// `w.x` 唯一的类型出处（§7.1 的等价展开真把集合元素发进那一个形参位）。
    /// 改前这张表看不见它 ⇒ 无注解的 `x` 落到 D2"要求注解"，实测 `build` 退 **2**。
    #[test]
    fn over_element_type_propagates_from_a_top_level_and_over() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-26：同一条 `jump and … over …` 写在 §3.5.2 块语句**里**也算入边 ——
    /// 复现样例 `target/scratch/batch-p126/samples/s05_block_jump_and_derive.rscel`
    /// （改前 `check OK` 退 0 + `build` 退 **2**，改后退 **0** 并跑出 `done= 3`）。
    /// 单独一条：P1-23 把**入边实参**那一支送进了块语句，这一格证明 over 那一支跟上了
    /// 同一个扫描面，而不是只有顶层能用。
    #[test]
    fn over_element_type_propagates_from_a_and_over_inside_a_block() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-26：**落位按被调方 receive 顺序取第一个空槽**，与生成器的 `item_at`
    /// 同源。`receive(cfg, x)` + `go with(5i64 -> cfg)` ⇒ 元素进的是 `x`（第 2 槽），
    /// 而 `cfg` 用实参自己的类型。写成"永远填第 0 位"这一格就红。
    #[test]
    fn over_element_lands_on_the_receive_position_left_empty() {
        let src = r#"
cell main;
receive();
let items: Vec<String> = vec!["a".to_string()];
jump and w go with(5i64 -> cfg) over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(cfg, x);
out("cfg=", cfg);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "cfg"), Some("i64"), "显式实参占住第 0 槽");
        assert_eq!(env.declared_type("w", "x"), Some("String"), "over 元素进第一个空槽");
    }

    /// `docs/05` P1-26：`filter` / `take` / `skip` 是**类型保持**的适配器
    /// （`Iterator::filter` 的谓词收 `&Item`，`Item` 不变），所以它们不挡住这一格。
    #[test]
    fn over_element_type_survives_the_type_preserving_ops() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64, 3i64];
jump and w over items |> filter(|v| *v > 0i64) |> skip(1usize) |> take(2usize) concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// D2 的红线：`map` / `flat_map` **换掉**元素类型，而闭包的返回类型在这张表里没有
    /// 来源 ⇒ 不猜，照旧落到"要求注解"。摘掉 `over_element_type` 里那一句 `any(...)`
    /// 闸门，这一格会红在 `map` 那一支上。
    #[test]
    fn a_mapping_over_pipeline_is_never_guessed() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items |> map(|v| v.to_string()) concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None, "map 之后的元素类型推不出，不许猜");
    }

    /// D2 的红线之二：集合类型本身推不出 ⇒ 一律"要求注解"。这里的不带注解的
    /// `let items = (1..=3i64).collect();` 是推不出的一格（`collect` 不是这张表认识的
    /// 构造器）；同一行**写上** `: Vec<i64>` 就换个答案 —— 注解是规则 1，
    /// `bench/pipeline_and.rscel` 正是那种带注解的形状。
    #[test]
    fn an_unresolvable_collection_still_demands_an_annotation() {
        let src = r#"
cell main;
receive();
let items = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None);
    }

    /// 同一把尺子的对照组：`let` 带注解 ⇒ 集合类型走规则 1（注解），元素类型就推得出。
    /// 与上一条配对写，是为了钉住"这一格推不出的原因是**注解缺失**，不是 over 那一支没实现"。
    #[test]
    fn an_annotated_collection_gives_the_element_type() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-26 的**注解优先**闸门：over 元素不许覆盖显式注解（D2 第一规则）。
    /// `receive(x: String)` + `over items`（`Vec<i64>`）⇒ 这张表里仍是 `String`，
    /// 冲突交给 rustc 在调用点判，而不是被传播悄悄改成 `i64`。
    #[test]
    fn over_element_type_does_not_override_annotation() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x: String);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("String"));
    }

    /// `docs/05` P1-26 的反面：多目标 + `over` 时生成器走的是 `from_tuple = true`
    /// （每目标各 1 个实例，元素不进形参位，契约期另有 RSC-E051 拦那种写法）⇒
    /// 传播侧也不许把它当成入边，否则那两个键会拿到一个生成物里根本没收到的类型。
    #[test]
    fn a_multi_target_and_over_does_not_propagate_the_element() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and a, b over items group g1;
jump sync g1;
exit go with();

cell a;
receive(k);
exit go with();

cell b;
receive(k);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("a", "k"), None);
        assert_eq!(env.declared_type("b", "k"), None);
    }

    /// `docs/05` P1-26：over 那一支在**不动点循环里**，不只是一趟直读 ——
    /// 集合本身可能是又一个无注解键（`top` 把 `Vec<i64>` 喂给 `main.items`），
    /// 元素类型要靠接力才推得出。把它改成"只在第一轮推 over"这一格就红。
    #[test]
    fn over_element_propagation_chains_through_an_inbound_receive_key() {
        let src = r#"
cell top;
receive();
let seed: Vec<i64> = vec![1i64, 2i64];
jump main go with(seed -> items);
exit go with();

cell main;
receive(items);
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("main", "items"), Some("Vec<i64>"));
        assert_eq!(env.declared_type("w", "x"), Some("i64"), "两跳要能接力");
    }

    /// 剥壳判据本身逐条钉住：认不出的写法只会**漏推**（回落"要求注解"），绝不许给出
    /// 一个凭空的类型。`&Vec<i64>` 尤其要紧 —— 那种集合 `.into_iter()` 出来的元素是
    /// `&i64`，剥成 `i64` 就是猜错类型。
    #[test]
    fn vec_element_type_strips_only_a_bare_vec() {
        assert_eq!(vec_element_type("Vec<i64>").as_deref(), Some("i64"));
        assert_eq!(vec_element_type("Vec<Vec<i64>>").as_deref(), Some("Vec<i64>"));
        assert_eq!(vec_element_type("Vec<HashMap<String, i64>>").as_deref(), Some("HashMap<String, i64>"));
        assert_eq!(vec_element_type("&Vec<i64>"), None);
        assert_eq!(vec_element_type("std::vec::Vec<i64>"), None);
        assert_eq!(vec_element_type("Vec<i64> + Vec<i64>"), None, "收尾的 > 不是开头那一个");
        assert_eq!(vec_element_type("Vec<>"), None);
        assert_eq!(vec_element_type("i64"), None);
    }

    /// `docs/05` P1-27 ① 的**对照组**：`let v` 写在顶层时，块外那条 `jump` 的实参推得出 `i64`
    /// （P1-23 那一批就已经是 `Some`）。与下面那一格配对写 —— 只留块那一格会被"顶层本来就能过"
    /// 顶掉，看不出本批动的是 `let` 那一侧的扫描面。
    #[test]
    fn top_level_let_rhs_feeds_an_inbound_edge() {
        let src = r#"
cell main;
receive();
let v = 7i64;
jump w go with(v -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-27 ①：右值绑在 §3.5.2 块语句**里**的那条 `let` 上 ⇒ 改前这张表看不见它，
    /// `w.x` 落到 D2 那句"推不出就要求注解"（复现样例 `target/scratch/batch-p127/samples/
    /// s01_block_let_arg.rscel`：改前 `check OK` 退 0 + `build` 退 **2**，改后退 **0** 并跑出
    /// `w got= 7`）。生成器对块语句是逐字发射的（`emit_rust_block`），块里那条 `let` 与那条
    /// `jump` 真会一起进同一个函数体 ⇒ 这就是同一格入边的右值，不是"另一种语义"。
    #[test]
    fn block_scoped_let_rhs_feeds_an_inbound_edge() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v = 7i64; jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            Some("i64"),
            "块里那条 let 的右值也是 w.x 这条入边的来源"
        );
    }

    /// `docs/05` P1-27 ①：块内扫描是**递归**的 —— 两层块里那条 `let` 同样算来源
    /// （样例 `s03_nested_block_let.rscel`）。写成两格而不是一格：只测一层时
    /// "各看一层"那种半吊子写法也能过（与 P1-23 的 `s04` 同一手法）。
    #[test]
    fn nested_block_scoped_let_rhs_feeds_an_inbound_edge() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { if n > 1 { let v = 7i64; jump w go with(v -> x); } }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `match` 分支体也是块语句 ⇒ 分支里那条 `let` 同样进得来（样例 `s11`）。
    /// 单独一条：分支头的 glue 文本（`1i64 => `、`_ => `）走的是 `RawBlockPart::Text`，
    /// 与 `if` 那一格分派路径不同，认错了就是整格 `None`。
    #[test]
    fn let_rhs_inside_a_match_arm_block_feeds_an_inbound_edge() {
        let src = r#"
cell main;
receive();
let n = 1i64;
match n { 1i64 => { let v = 7i64; jump w go with(v -> x); } _ => { die; } }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-27 ①：块内那个右值参与的是**不动点传播**，不只是一趟直读 ——
    /// main 块里 `let v` 喂 `b.y`，b 顶层再 `jump a go with(y -> x)` ⇒ `a.x` 也要推得出
    /// （样例 `s04_block_let_two_hops.rscel`）。这一格钉住"扩了扫描面之后接力仍然成立"。
    #[test]
    fn block_scoped_let_rhs_still_chains_through_two_hops() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v = 7i64; jump b go with(v -> y); }
exit go with();

cell b;
receive(y);
jump a go with(y -> x);

cell a;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("b", "y"), Some("i64"));
        assert_eq!(env.declared_type("a", "x"), Some("i64"), "两跳要能接力");
    }

    /// 两个平级块各绑一个同名 `let` 而**写法不同** ⇒ 各答各的：每条入边都在自己那个引用点上
    /// 取自己块里的绑定，`w.x` 由**源文本顺序里第一条**边签下 `i64`（样例 `s07`）。
    ///
    /// 改前这一格是 `None`（"各块写法完全一致才采纳"那把尺子），因为它判不出实参取用的是
    /// 哪一个绑定；位置穿进来之后就不存在"判不出"了 —— 每个引用点各自唯一确定。
    /// **代价（已登记，不是本批能一并吃的）**：第二条边送的是 `String`，与已签下的 `i64`
    /// 冲突，而契约期没有"同一个键收到两种类型"这条规则 ⇒ 落到 rustc `E0308` 上
    /// （`s07` 改前改后都退 **2**，只是诊断从 rscel 那句"无法确定类型"换成 rustc 的类型不匹配）。
    /// 这一格改名前叫 `two_differently_written_block_bindings_are_never_guessed`。
    #[test]
    fn two_block_bindings_each_answer_at_their_own_reference_point() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v = 7i64; jump w go with(v -> x); }
if m > 0 { let v = "s".to_string(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            Some("i64"),
            "第一条边在自己块里取到 7i64；第二条边的 String 由 rustc 拦（见上面那段代价）"
        );
    }

    /// 同一把尺子的对照组：两个块**逐字同写法** ⇒ 两个引用点各自得到同一个答案。
    /// 与上一条配对写，钉住"上一格换答案的原因是位置裁决，不是块内那一支没实现"。
    #[test]
    fn identical_block_bindings_are_adopted() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v = 7i64; jump w go with(v -> x); }
if m > 0 { let v = 7i64; jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-27 ② (a) 的**正面那一格**：引用点写在块里 ⇒ 取块里那一个绑定（Rust 的
    /// 遮蔽），顶层同名那条不再抢答。改前这一格签出 `String`、而实参是块里的 `i64` ⇒ 撞 rustc
    /// `E0308`（样例 `s05`：改前退 **2**，改后退 **0** 跑出 `w got= 7`）。
    /// 这一格改名前叫 `a_top_level_binding_still_wins_over_a_block_one_for_now`（① 那批钉的现状）。
    #[test]
    fn a_block_binding_wins_at_a_reference_inside_that_block() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let v = "s".to_string();
if n > 0 { let v = 7i64; jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            Some("i64"),
            "引用点在块里 ⇒ 取块里那一个绑定，与 Rust 的词法作用域一致"
        );
    }

    /// (a) 的**承重新格**：同一份 Cell 里两个引用点各取一个同名绑定 ⇒ 两条入边签下**不同**类型。
    /// 这一格是位置感知唯一能答对、任何"整份 Cell 找第一个/最后一个"都必错的形状
    /// （样例 `s22`：改前退 **2** 撞 `E0308`，改后退 **0** 跑出 `outer= s` + `u len= 1`）。
    #[test]
    fn two_references_to_one_name_get_their_own_types() {
        let src = r#"
cell main;
receive();
let n = 0i64;
let v = "s".to_string();
if n > 0 { let v = 7i64; jump w go with(v -> x); }
jump u go with(v -> y);

cell w;
receive(x);
out("x=", x);
exit go with();

cell u;
receive(y);
out("y=", y);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"), "块里那个引用点取块里的绑定");
        assert_eq!(env.declared_type("u", "y"), Some("String"), "块外那个引用点取顶层的绑定");
    }

    /// **反面闸门 ①**（(a) 的另一半，别只测"内层赢"）：块已经闭合 ⇒ 它里面的绑定对块外的
    /// 引用点**不可见**。改前这一格会从块里捞出 `7i64` 并签给一个 Rust 根本看不见的名字
    /// （样例 `s23`：改前退 **2** 撞 `E0425 cannot find value`，改后退 **2** 停在 D2 那句
    /// "无法确定类型"）—— 两臂都退 2，但改后那句是 rscel 自己的话，不再把锅甩给 rustc。
    /// 摘掉 `visible_text` 里"`RustBlock` 不贡献片段"那一条，这一格会红成 `Some("i64")`。
    #[test]
    fn a_binding_inside_a_closed_block_is_not_visible_outside() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v = 7i64; out("inner=", v); }
jump w go with(v -> x);

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            None,
            "块外那个引用点看不见块里的绑定 ⇒ 要求注解，绝不猜"
        );
    }

    /// **反面闸门 ②**：绑定写在引用点**之后** ⇒ 在那一处还没生效（Rust 会报 `E0425`）。
    /// 改前顶层那圈扫描是"整份 body 里找第一个同名 `let`"，不看前后 ⇒ 签出一个引用点上
    /// 根本不存在的名字（样例 `s24`：改前退 **2** 撞 `E0425`，改后退 **2** 停在"无法确定类型"）。
    #[test]
    fn a_binding_declared_after_the_reference_is_not_visible() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { jump w go with(v -> x); }
let v = 7i64;
out("v=", v);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None, "靠后的绑定在那一处还没生效");
    }

    /// 同一层里**靠后**的 `let` 遮蔽靠前的（Rust 词法作用域），所以取最后一次绑定：
    /// 这一格改前签 `i64`（"第一个同名命中"那把尺子）而实参是 `String` ⇒ 撞 `E0308`
    /// （样例 `s25`：改前退 **2**，改后退 **0** 跑出 `w len= 1`）。
    #[test]
    fn the_last_binding_at_one_level_wins() {
        let src = r#"
cell main;
receive();
let v = 7i64;
let v = "s".to_string();
jump w go with(v -> x);

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("String"));
    }

    /// 上一条的块内那一份（样例 `s26`）：同一个块里两条同名 `let`，引用点取靠后那条。
    /// 改前这一格是 `None`（两块/两条写法不同就不采纳），改后是 `String` 且退 **0**。
    /// 单独一条：块内那一层的片段是 `RawBlockPart::Text`，与顶层的 `Stmt::RawRust` 分派路径不同。
    #[test]
    fn the_last_binding_inside_one_block_wins() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v = 7i64; let v = "s".to_string(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("String"));
    }

    /// 两层嵌套块都绑了同一个名字 ⇒ **最内层**赢（不只是"块赢顶层"，层与层之间也要排序）。
    #[test]
    fn the_innermost_of_two_nested_bindings_wins() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v = "s".to_string(); if n > 1 { let v = 7i64; jump w go with(v -> x); } }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// **反面闸门 ③**：右值递归用的是"**那条 `let` 自己那一处**"的可见链（`&visible[at..]`），
    /// 不是引用点那一处。这一格里 `let a = v;` 写在 `let v = 7i64;` **之前** ⇒ 在那一处 `v`
    /// 还没生效（Rust 会报 `E0425`），所以 `a` 推不出（样例 `s30`：改前退 **2** 撞 `E0425`，
    /// 改后退 **2** 停在"无法确定类型"）。截链那一句摘掉，这一格会红成 `Some("i64")`。
    #[test]
    fn a_rhs_is_resolved_where_its_own_let_sits() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let a = v; let v = 7i64; jump w go with(a -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None, "那条 let 的位置上 v 还没生效");
    }

    /// 块内 `extern rust{}` 里的 `let` **右值**也是本层的一条绑定（样例 `s28`：改前退 **2**
    /// 报"无法确定类型"，改后退 **0** 跑出 `w got= 7`）。改前只有**注解**那一支认块内
    /// `extern rust{}`（P1-27 ② (b) 的 `s21`），右值那一支不认 ⇒ 同一段文本两种口径；
    /// 统一的可见片段链把这处不对称抹平了。生成器侧的证据：`emit_stmt` 把 `body.text`
    /// 直接写进 Cell 函数体、**不补花括号**，所以它里面的 `let` 就是本层的普通绑定。
    #[test]
    fn a_let_rhs_in_a_block_scoped_extern_rust_is_a_type_source() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ let v = 7i64; } jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// 上一条的顶层那一份（样例 `s29`）：Cell 顶层 `extern rust{ let v = 7i64; };` 里的右值
    /// 同样进规则 6。改前顶层那圈只认 `Stmt::RawRust` ⇒ 退 **2**；改后退 **0** 跑出 `w got= 7`。
    #[test]
    fn a_let_rhs_in_a_top_level_extern_rust_is_a_type_source() {
        let src = r#"
cell main;
receive();
extern rust{ let v = 7i64; };
jump w go with(v -> x);

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// `docs/05` P1-27 ② (b)：块里那条**带注解** `let v: Vec<i64> = …` 的注解也是 D2 规则 1 的
    /// 来源。改前推不出（`find_let_annotation` 只扫顶层），而这一格的右值 `(1..=3i64).collect()`
    /// 本身也推不出（规则 5 不认 `collect`）⇒ 唯一能救它的注解被扫描面挡住（样例 `s09`：两臂都退
    /// **2** 报"无法确定类型"）；改后退 **0** 并跑出 `len= 3`。与下面那格（同一写法放顶层）配对：
    /// 两格唯一的区别是那条 `let` 写在哪一层。
    #[test]
    fn an_annotated_let_inside_a_block_is_a_type_source() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            Some("Vec<i64>"),
            "块里那条 let 的注解也是 w.x 这条入边的来源"
        );
    }

    /// 对照组：同一条带注解的 `let` 写在顶层 ⇒ 规则 1 命中，推得出 `Vec<i64>`（改前改后逐字相同）。
    #[test]
    fn an_annotated_let_at_top_level_is_a_type_source() {
        let src = r#"
cell main;
receive();
let v: Vec<i64> = (1..=3i64).collect();
jump w go with(v -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// 块内扫描是**递归**的 —— 两层块里那条带注解的 `let` 同样算来源。写成两格而不是一格：
    /// 只测一层时"各看一层"那种半吊子写法也能过（与 P1-27 ① 的 `s03` 同一手法）。
    #[test]
    fn an_annotated_let_in_a_nested_block_is_a_type_source() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { if n > 1 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); } }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// `match` 分支体也是块语句 ⇒ 分支里那条带注解的 `let` 同样进得来。单独一条：分支头的 glue
    /// 文本（`1i64 => `、`_ => `）走的是 `RawBlockPart::Text`，与 `if` 那一格分派路径不同。
    #[test]
    fn an_annotated_let_in_a_match_arm_block_is_a_type_source() {
        let src = r#"
cell main;
receive();
let n = 1i64;
match n { 1i64 => { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); } _ => { die; } }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// D6 允许块内再写 `extern rust{}` ⇒ 那一层里的带注解 `let` 同样是本 Cell 的局部绑定，
    /// 与顶层 `extern rust{}` 同口径（样例 `s21`：改前退 **2** 报"无法确定类型"，改后退 **0**
    /// 并跑出 `len= 3` —— 端到端实测过生成物真把那个 `let` 与那条 `jump` 发进同一个函数体）。
    #[test]
    fn an_annotated_let_in_a_block_scoped_extern_rust_is_a_type_source() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ let v: Vec<i64> = (1..=3i64).collect(); } jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// `let mut v: T = …` 的 mut 形式同样认（注解在 `mut` 之后，剥壳顺序错了就整格 `None`）。
    #[test]
    fn a_mut_annotated_let_inside_a_block_is_a_type_source() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let mut v: Vec<i64> = Vec::new(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// 块内那个注解参与的是**不动点传播**，不只是一趟直读：main 块里 `let v: Vec<i64>` 喂 `b.y`，
    /// b 顶层再 `jump a go with(y -> x)` ⇒ `a.x` 也要推得出。钉住"扩了扫描面之后接力仍然成立"。
    #[test]
    fn a_block_annotation_still_chains_through_two_hops() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump b go with(v -> y); }
exit go with();

cell b;
receive(y);
jump a go with(y -> x);

cell a;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("b", "y"), Some("Vec<i64>"));
        assert_eq!(env.declared_type("a", "x"), Some("Vec<i64>"), "两跳要能接力");
    }

    /// 两个平级块给同一个名字写**不同**的注解 ⇒ 各答各的：每条入边在自己那个引用点上取
    /// 自己块里的注解，`w.x` 由源文本顺序里第一条边签下 `Vec<i64>`（样例 `s16`）。
    /// 改前是 `None`（"各块注解完全一致才采纳"那把尺子）。**代价与 `s07` 那一条同族**：
    /// 第二条边送的是 `Vec<String>`，契约期没有"同一个键收到两种类型"这条规则 ⇒ 落到 rustc
    /// `E0308`（`s16` 改前改后都退 **2**，诊断从"无法确定类型"换成类型不匹配）。
    /// 这一格改名前叫 `two_blocks_annotating_a_name_differently_are_never_guessed`。
    #[test]
    fn two_block_annotations_each_answer_at_their_own_reference_point() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }
if m > 0 { let v: Vec<String> = Vec::new(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            Some("Vec<i64>"),
            "第一条边在自己块里取到 Vec<i64>；第二条边的 Vec<String> 由 rustc 拦"
        );
    }

    /// 同一把尺子的对照组：两个块的注解**逐字相同** ⇒ 两个引用点各自得到同一个答案
    /// （两个右值写法不同也不影响：那一条绑定写了注解就用注解，不去递归右值）。
    /// 与上一条配对写，钉住"上一格换答案的原因是位置裁决，不是块内那一支没实现"。
    #[test]
    fn identical_block_annotations_are_adopted() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }
if m > 0 { let v: Vec<i64> = (4..=6i64).collect(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// (a) 落地：顶层那条**带注解**的绑定不再压过引用点真正取用的块内注解
    /// （样例 `s31`：改前退 **2** 撞 `E0308`，改后退 **0** 跑出 `len= 3`）。
    /// 这一格改名前叫 `a_top_level_annotation_still_wins_over_a_block_one`（(b) 那批的反面闸门 ①，
    /// 当时钉的是"块内注解不越过顶层注解"那条保守回落；回落在 (a) 里被位置裁决替掉了）。
    #[test]
    fn a_block_annotation_wins_over_a_top_level_one_inside_that_block() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let v: String = "s".to_string();
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// 同一格的顶层那一份**无注解**（样例 `s17`：改前退 **2** 撞 `E0308`，改后退 **0** 跑出
    /// `len= 3`）。这一格是 (b) 那批"严格加性"的承重点，(a) 把它翻过来 —— 翻的依据不是
    /// "块内优先"这种新口径，而是引用点确实在块里。
    /// 改名前叫 `a_top_level_unannotated_binding_still_wins_over_a_block_annotation`。
    #[test]
    fn a_block_annotation_wins_over_a_top_level_unannotated_binding() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let v = "s".to_string();
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// 顶层绑了同一个名字但那个右值推不出 ⇒ 位置裁决照样给出块内那个注解
    /// （样例 `s18`：改前退 **2** 报"无法确定类型"，改后退 **0** 跑出 `len= 3`）。
    /// 改名前叫 `an_unresolvable_top_level_binding_is_not_rescued_by_a_block_annotation`
    /// （(b) 那批的反面闸门 ③，钉的是"宁可停在退 2 也不换一个可能错的答案"）。
    #[test]
    fn a_block_annotation_rescues_an_unresolvable_top_level_binding() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let v = compute_something(n);
if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("Vec<i64>"));
    }

    /// **反面闸门 ④（"绝不猜"在新判据下的那一半）**：反过来 —— 块内那条绑定**自己推不出**、
    /// 而顶层那条带注解 ⇒ 不许拿外层的注解去救内层的绑定（样例 `s27`：两臂都退 **2**，
    /// 改前是 rustc `E0425`（`compute_something` 不存在），改后是 D2 那句"无法确定类型"）。
    /// 改前这一格会签出顶层的 `Vec<i64>`，那正是"注解全局先于右值"抢答绑定之争的结果。
    #[test]
    fn an_unresolvable_inner_binding_is_not_rescued_by_an_outer_annotation() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let v: Vec<i64> = (1..=3i64).collect();
if n > 0 { let v = compute_something(n); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("w", "x"),
            None,
            "内层那条绑定遮蔽了外层注解，而它自己推不出 ⇒ 要求注解"
        );
    }

    /// 多包 receive 的类型来自**顶层**那条 `jump and … group g1` 的目标 Cell（对照组）。
    #[test]
    fn multi_pkg_type_comes_from_a_top_level_group_creator() {
        let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("main", "A"), Some("i64"));
    }

    /// `docs/05` P1-20（2026-10-16 裁定「§3.5.2 块语句就是 group 与多包 receive 别名的绑定
    /// 作用域」）：创建者搬进块里之后，D2 那张 `group → 目标 Cell` 表必须照样看得见它。
    /// 改前只扫顶层 `cell.body` ⇒ 这一格什么类型都推不出来，`collect_type_errors` 落到
    /// D2 那句"推不出就要求注解"上（实测 `build` 退 2 报
    /// `cell \`main\` 的 receive 键 \`A\`（别名 \`a\`）无法确定类型`）—— 而 gen 本来就会
    /// 递归发射块里那条 `jump and`（`emit_rust_block` → `emit_stmt` → `emit_jump`），组是真
    /// 造出来的、`wait()` 是真发的，所以这不是"另一种语义"，是那张表漏了一层扫描。
    ///
    /// 与上一条配对写：只留这一条会被"顶层那格本来就能过"顶掉，看不出本批动的到底是哪一处。
    #[test]
    fn multi_pkg_type_comes_from_a_group_created_inside_a_block() {
        let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = items.len();
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out("A=", a); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(
            env.declared_type("main", "A"),
            Some("i64"),
            "块里创建的组也是这条别名唯一的类型出处"
        );
    }

    #[test]
    fn literal_and_constructor_kinds() {
        let c = cell(
            "t",
            r#"
cell t;
receive();
let s: String = String::new();
let v = vec![1, 2, 3];
let f = 1.5;
let b = true;
exit go with();
"#,
        );
        let env = TypeEnv::default();
        assert_eq!(env.resolve_in(&c, "s", &at_end(&c)).as_deref(), Some("String"));
        assert_eq!(env.resolve_in(&c, "v", &at_end(&c)).as_deref(), Some("Vec<i64>"));
        assert_eq!(env.resolve_in(&c, "f", &at_end(&c)).as_deref(), Some("f64"));
        assert_eq!(env.resolve_in(&c, "b", &at_end(&c)).as_deref(), Some("bool"));
        assert_eq!(env.resolve_in(&c, "5i64", &at_end(&c)).as_deref(), Some("i64"));
        assert_eq!(env.resolve_in(&c, "\"hi\"", &at_end(&c)).as_deref(), Some("&'static str"));
        assert_eq!(env.resolve_in(&c, "1 + 2", &at_end(&c)).as_deref(), Some("i64"));
        assert_eq!(env.resolve_in(&c, "1 < 2", &at_end(&c)).as_deref(), Some("bool"));
    }

    #[test]
    fn unknown_expression_resolves_to_none() {
        // 推不出时必须返回 None（由生成阶段要求注解），不能猜。
        let c = cell("t", "cell t;\nreceive();\nexit go with();");
        let env = TypeEnv::default();
        assert_eq!(env.resolve_in(&c, "mystery_call()", &at_end(&c)), None);
        assert_eq!(env.resolve_in(&c, "Vec::new()", &at_end(&c)), None);
        assert_eq!(env.resolve_in(&c, "unknown_ident", &at_end(&c)), None);
    }

    #[test]
    fn arc_wrapper_infers_inner_type() {
        let src = r#"
cell a;
receive(h);
exit go with();

cell b;
receive();
jump a go with(Arc::new(7) -> h);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("a", "h"), Some("Arc<i64>"));
    }

    // ------------------------------------------------------------ 规则 4：extern rust fn 签名

    /// 顶层 `extern rust {}` 里 `fn f(..) -> T` 的 `T` 是用户写下的权威事实，
    /// 采纳它不是"猜"；P0-2 的原始缺陷就是这个来源缺席，附录 A.6 样例只能
    /// 生成一串 `compile_error!`。
    #[test]
    fn extern_rust_fn_return_type_is_an_inference_source() {
        let src = r#"
extern rust {
    fn fast_mul(a: i64, b: i64) -> i64 { a.wrapping_mul(b) }
    fn greet(name: String) -> String { name }
};

cell main;
receive();
let p = fast_mul(6, 7);
jump sink go with(p -> n);
exit go with(greet("x".to_string()) -> s);

cell sink;
receive(n);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("sink", "n"), Some("i64"), "let RHS → fn 签名两跳都要能推");
        let main = rscel_parser::parse_program(src, 0).program.cell("main").unwrap().clone();
        assert_eq!(
            env.resolve_in(&main, "greet(\"x\".to_string())", &at_end(&main)).as_deref(),
            Some("String")
        );
    }

    /// 参数表带生命周期标注时**不能**把整段文本当字符字面量吃掉：
    /// 漏登记只是"要求注解"，而吃掉后面的声明会给出错误的类型。
    #[test]
    fn lifetime_in_params_does_not_swallow_later_declarations() {
        let src = r#"
extern rust {
    fn takes_ref(s: &'static str) -> bool { !s.is_empty() }
    fn later() -> f64 { 0.5 }
};

cell main;
receive();
exit go with(later() -> v);
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        let main = rscel_parser::parse_program(src, 0).program.cell("main").unwrap().clone();
        assert_eq!(env.resolve_in(&main, "later()", &at_end(&main)).as_deref(), Some("f64"));
        assert_eq!(
            env.resolve_in(&main, "takes_ref(\"a\")", &at_end(&main)).as_deref(),
            Some("bool")
        );
    }

    #[test]
    fn unit_return_is_recorded_as_unit() {
        let src = r#"
extern rust {
    fn shout(msg: String) { println!("{msg}"); }
};

cell main;
receive();
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        let main = rscel_parser::parse_program(src, 0).program.cell("main").unwrap().clone();
        assert_eq!(
            env.resolve_in(&main, "shout(\"hi\".to_string())", &at_end(&main)).as_deref(),
            Some("()")
        );
    }

    /// D2 的红线：同名 fn 携带不同返回类型时**不选一个**，回落到"要求注解"。
    #[test]
    fn ambiguous_fn_names_are_never_guessed() {
        let src = r#"
extern rust {
    fn dup() -> i64 { 0 }
};
extern rust {
    fn dup() -> String { String::new() }
};

cell main;
receive();
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        let main = rscel_parser::parse_program(src, 0).program.cell("main").unwrap().clone();
        assert_eq!(env.resolve_in(&main, "dup()", &at_end(&main)), None);
    }

    /// Cell 内 `extern rust{}` 是语句（D6），它声明的 fn 遮蔽同名顶层 item。
    #[test]
    fn cell_local_fn_shadows_global_one() {
        let src = r#"
extern rust {
    fn pick() -> i64 { 0 }
};

cell main;
receive();
extern rust { fn pick() -> String { String::new() } };
exit go with();

cell other;
receive();
exit go with(pick() -> v);
"#;
        let prog = rscel_parser::parse_program(src, 0).program;
        let env = TypeEnv::build(&prog);
        let main = prog.cell("main").unwrap();
        let other = prog.cell("other").unwrap();
        assert_eq!(
            env.resolve_in(main, "pick()", &at_end(main)).as_deref(),
            Some("String"),
            "本 Cell 的声明优先"
        );
        assert_eq!(
            env.resolve_in(other, "pick()", &at_end(other)).as_deref(),
            Some("i64"),
            "看不见 main 的局部声明"
        );
    }

    /// §3.5.2 块语句里那个 `extern rust{}` 声明的 `fn`，够得到**写在同一块里**的那条入边
    /// （样例 `s20`：改前 `check` 退 0 而 `build` 退 2 报"无法确定类型"，`docs/05` P1-27 ② (c)）。
    #[test]
    fn a_fn_declared_inside_a_block_reaches_the_edge_written_there() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ fn helper() -> i64 { 7 } } jump w go with(helper() -> x); }
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// 块内 `fn` **遮蔽** Cell 顶层的同名 item（裁定值：算遮蔽不算歧义），而引用点写在
    /// 那一块**之外**时仍走外层那个 —— 已闭合的花括号里的声明对块外不可见（样例 `s32`：
    /// 改前两条边都被顶层那个 `String` 签下，内层那条实参是 `i64` ⇒ 撞 rustc E0308）。
    #[test]
    fn a_block_fn_shadows_the_cell_level_one_only_inside_that_block() {
        let src = r#"
cell main;
receive();
let n = 3i64;
extern rust{ fn pick() -> String { "outer".to_string() } };
if n > 0 { extern rust{ fn pick() -> i64 { 7 } } jump wi go with(pick() -> x); }
if n > 0 { jump wo go with(pick() -> x); }
exit go with();

cell wi;
receive(x);
exit go with();

cell wo;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("wi", "x"), Some("i64"), "块内那个赢");
        assert_eq!(env.declared_type("wo", "x"), Some("String"), "块外仍走外层那个");
    }

    /// 块内与外层同名**同**返回类型 ⇒ 采纳，且**不许**因为出现两次就记成歧义（条目验收 ①，
    /// 样例 `s33`：两臂都退 0，这一格是"加了位置那一级也没把它弄歧义"的控制组）。
    #[test]
    fn a_block_fn_agreeing_with_the_outer_one_is_adopted_not_ambiguous() {
        let src = r#"
cell main;
receive();
let n = 3i64;
extern rust{ fn pick() -> i64 { 1 } };
if n > 0 { extern rust{ fn pick() -> i64 { 7 } } jump w go with(pick() -> x); }
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// 签名认不出就**什么都不登记**（条目验收 ③，样例 `s34`）：带泛型参数表的 `fn f<T>(..)`
    /// 今天就不解析（`<` 的配平要懂 Rust 语法才靠得住），块内那一份也是同一个姿态 ——
    /// 照旧落到"要求注解"，绝不拿 `T` 或实参的字面类型去猜。
    #[test]
    fn an_unparsable_block_fn_signature_registers_nothing() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ fn pick<T>(v: T) -> T { v } } jump w go with(pick(7i64) -> x); }
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None);
    }

    /// **同一层**里两个同名 `fn` 带不同返回类型仍是歧义（D2 的红线，位置那一级没有把它松开）：
    /// 遮蔽只发生在**跨层**之间；同层两个声明在生成物里会落进同一个函数体，rustc 自己就 E0428。
    #[test]
    fn two_block_fns_at_one_level_are_still_ambiguous() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ fn dup() -> i64 { 0 } fn dup() -> String { String::new() } } jump w go with(dup() -> x); }
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None);
    }

    /// 内层那一处**自己**歧义时，不许回落到外层那个同名 `fn` 去答（D2 的红线：调用点指向的是
    /// 内层声明，它认不出就是认不出）。外层那个 `i64` 在生成物里被内层遮蔽 ⇒ 拿它当答案就是猜。
    #[test]
    fn an_ambiguous_block_fn_does_not_fall_back_to_the_outer_one() {
        let src = r#"
cell main;
receive();
let n = 3i64;
extern rust{ fn dup() -> i64 { 0 } };
if n > 0 { extern rust{ fn dup() -> String { String::new() } fn dup() -> bool { true } } jump w go with(dup() -> x); }
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None);
    }

    /// 两个**平级**块各自声明同名 `fn` 而返回类型不同 ⇒ 各条边各得自己那一块的类型（样例 `s35`）。
    /// 这一格与 `let` 那支的 P1-28 形状相同而结论相反：`fn` 是 item，块结束就出作用域，
    /// 两个平级块的声明互不可见 ⇒ 不存在"同一个键收到两种类型"，两边都推得出。
    #[test]
    fn two_sibling_blocks_reach_their_own_edges_with_their_own_fn() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ fn helper() -> i64 { 7 } } jump w1 go with(helper() -> x); }
if n > 0 { extern rust{ fn helper() -> String { "s".to_string() } } jump w2 go with(helper() -> x); }
exit go with();

cell w1;
receive(x);
exit go with();

cell w2;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w1", "x"), Some("i64"));
        assert_eq!(env.declared_type("w2", "x"), Some("String"));
    }

    /// Cell **顶层**的 `fn` 写在引用点**之后**照样可见（样例 `s36`）：Rust 的 item 在函数体里
    /// 提升，而可见片段链只带引用点之前的片段 ⇒ 这一格靠的是"本 Cell 顶层不看位置"那一级回落。
    /// 撤掉那一级这一条就红（今天编得过的程序被打回"要求注解" = 非加性）。
    #[test]
    fn a_cell_level_fn_declared_after_the_reference_point_is_still_visible() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { jump w go with(helper() -> x); }
extern rust{ fn helper() -> i64 { 7 } };
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// 外层块里声明的 `fn` 对**嵌套**块里的引用点可见（样例 `s37`）：链是逐层往里带的。
    #[test]
    fn a_nested_block_sees_the_fn_of_the_block_around_it() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ fn helper() -> i64 { 7 } } if n > 1 { jump w go with(helper() -> x); } }
exit go with();

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
    }

    /// 块内 `fn` **不许漏到块外**那个引用点（样例 `s38`）：块随花括号闭合，生成物里那个 `fn`
    /// 也在 `if` 体内，块外调用它是 rustc 的 E0425 ⇒ 这里照旧回"要求注解"，不拿它当答案。
    #[test]
    fn a_block_fn_does_not_leak_to_a_reference_outside_the_block() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { extern rust{ fn helper() -> i64 { 7 } } out("inner=", helper()); }
jump w go with(helper() -> x);

cell w;
receive(x);
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        assert_eq!(env.declared_type("w", "x"), None);
    }

    /// 注释里的 `fn` 不是声明：采纳它等于凭空造一个类型。
    #[test]
    fn commented_out_fn_is_not_adopted() {
        let src = r#"
extern rust {
    // fn ghost() -> i64 { 0 }
    let tip = "fn ghost2() -> String { .. }";
};

cell main;
receive();
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        let main = rscel_parser::parse_program(src, 0).program.cell("main").unwrap().clone();
        assert_eq!(env.resolve_in(&main, "ghost()", &at_end(&main)), None);
        assert_eq!(env.resolve_in(&main, "ghost2()", &at_end(&main)), None);
    }

    /// 显式 `as <类型>` 仍然压过 fn 签名（D2 第一规则：注解优先）。
    #[test]
    fn explicit_as_beats_fn_signature() {
        let src = r#"
extern rust {
    fn wide() -> i64 { 0 }
};

cell main;
receive();
exit go with();
"#;
        let env = TypeEnv::build(&rscel_parser::parse_program(src, 0).program);
        let main = rscel_parser::parse_program(src, 0).program.cell("main").unwrap().clone();
        assert_eq!(env.resolve_in(&main, "wide() as f64", &at_end(&main)).as_deref(), Some("f64"));
    }

    /// 只有"整个表达式就是一次调用"才由签名代言；外层还有别的运算时不适用。
    #[test]
    fn only_a_bare_call_is_represented_by_its_signature() {
        assert_eq!(call_target("f(a, b)"), Some("f"));
        assert_eq!(call_target("f(a).len()"), None, "外层是方法调用，类型由 .len() 规则定");
        assert_eq!(call_target("f(a) + 1"), None);
        assert_eq!(call_target("mod::f(a)"), None, "路径调用不是裸标识符");
        assert_eq!(call_target("f::<T>(a)"), None, "turbofish 不解析签名泛型表");
        assert_eq!(call_target("(f(a))"), None, "外层括号由 strip_outer_parens 递归处理");
    }

    /// 尖括号在**类型引用**里不是小于号。判据只看紧邻括号的 token，
    /// 否则 `expr as Vec<i64>` 会被猜成 `bool` —— 凭空猜类型正是 D2 禁止的事。
    #[test]
    fn generic_type_after_as_is_not_read_as_a_comparison() {
        let c = cell("t", "cell t;\nreceive();\nexit go with();");
        let env = TypeEnv::default();
        assert_eq!(
            env.resolve_in(&c, "unknown_fn() as Vec<i64>", &at_end(&c)),
            None,
            "不得猜成 bool"
        );
        assert_eq!(env.resolve_in(&c, "unknown_fn() as HashMap<String, i64>", &at_end(&c)), None);
        // 真比较仍然照常判定（紧邻 token 是小写或数字）。
        assert_eq!(env.resolve_in(&c, "1 < 2", &at_end(&c)).as_deref(), Some("bool"));
        assert_eq!(env.resolve_in(&c, "a < b", &at_end(&c)).as_deref(), Some("bool"));
        assert_eq!(env.resolve_in(&c, "x.len() > 0", &at_end(&c)).as_deref(), Some("bool"));
        // 反向不误伤：右侧是全大写**常量**的比较，紧邻 token 大写但那不是类型引用
        // （判据要求文本以 `>` 收尾，只有泛型引用才是这种收尾）。
        assert_eq!(env.resolve_in(&c, "MAX > n", &at_end(&c)).as_deref(), Some("bool"));
        assert_eq!(env.resolve_in(&c, "n < LIMIT", &at_end(&c)).as_deref(), Some("bool"));
    }

    /// `looks_like_type_ref` 的两个判据单独钉住：`operator_type` 靠它决定要不要
    /// 把尖括号当成比较符。
    #[test]
    fn type_ref_detection_needs_both_the_token_and_the_closing_bracket() {
        assert!(looks_like_type_ref("Vec<i64>"));
        assert!(looks_like_type_ref("HashMap<String, i64>"));
        assert!(looks_like_type_ref("Box<dyn Fn(i32) -> i64>"));
        assert!(!looks_like_type_ref("MAX > n"), "右侧是常量，不是类型");
        assert!(!looks_like_type_ref("a < b"), "小写 token 是变量");
        assert!(!looks_like_type_ref("1 < 2"));
    }

    // ------------------------------------------------ 入边类型冲突（P1-28 ⇒ RSC-E054）

    /// 解析 + 建环境 + 收冲突：三步都是生产路径上的那三个函数，测试不另搭一套。
    fn conflicts(src: &str) -> Vec<ReceiveTypeConflict> {
        let p = rscel_parser::parse_program(src, 0);
        assert!(!p.has_errors(), "解析失败: {:#?}", p.diagnostics);
        let env = TypeEnv::build(&p.program);
        env.receive_type_conflicts(&p.program)
    }

    /// 一个键的冲突读数 → `(键名, 签名采用的那一侧, 其余各侧)`，类型文本按原样。
    fn one(c: &[ReceiveTypeConflict]) -> (String, String, Vec<String>) {
        assert_eq!(c.len(), 1, "应当恰好一条冲突: {:?}", c.iter().map(|x| (&x.cell, &x.key, x.distinct_types())).collect::<Vec<_>>());
        let k = &c[0];
        (k.key.clone(), k.winner.ty.clone(), k.others.iter().map(|e| e.ty.clone()).collect())
    }

    /// 正面：`docs/05` P1-28 的复现样例
    /// `target/scratch/batch-p127c/samples/s07_two_blocks_other_type.rscel` 的形状 ——
    /// 两个 §3.5.2 块各绑一个同名 `v`、类型不同，两条边都写 `-> x`。改前 `check OK` 退 0、
    /// `build` 退 **2**（rustc E0308，位置在生成文件里）；改后这一格被点名。
    #[test]
    fn two_in_edges_of_different_types_are_a_conflict() {
        let src = r#"
cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v = 7i64; jump w go with(v -> x); }
if m > 0 { let v = "s".to_string(); jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let c = conflicts(src);
        let (key, win, others) = one(&c);
        assert_eq!(key, "x");
        assert_eq!(win, "i64", "签名采用的是第一条推得出的边");
        assert_eq!(others, vec!["String".to_string()]);
        assert_eq!(c[0].cell, "w", "冲突记在**目标** Cell 上（键是它的）");
        assert_eq!(c[0].alias, "x", "没写 `as` 时别名 = 键名（§3.4.1 规则 2）");
        assert_eq!(c[0].distinct_types(), vec!["i64", "String"]);
        // 位置报在**对不上的那一侧**，不是报在 `receive` 上：那一行本身没写错。
        // （行号比独立样例文件少 1：这里的原文以换行开头，第 1 行是空行。）
        assert_eq!(c[0].others[0].src_cell, "main");
        assert_eq!((c[0].others[0].span.line, c[0].others[0].span.col), (7, 52));
        assert!(!c[0].others[0].via_over);
        assert!(c[0].others[0].origin().contains("cell main @ 7:52"), "{}", c[0].others[0].origin());
    }

    /// 闸门 ①：每条边推出的类型相同就不是冲突（同一个键被两条边喂同一个类型是常态）。
    #[test]
    fn same_type_on_every_edge_is_not_a_conflict() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell b;
receive();
let v = 9i64;
jump w go with(v -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        assert!(conflicts(src).is_empty(), "两条边都是 i64，不该报");
    }

    /// 闸门 ②：写了注解的键由注解定音（D2 规则 1），入边说什么都不算矛盾 ——
    /// 那种程序照旧交给 rustc 按注解去查两侧（报出来的是"实参与形参不符"，不是"两说并存"）。
    #[test]
    fn annotated_key_is_never_a_conflict() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell b;
receive();
jump w go with("s".to_string() -> x);
exit go with();

cell w;
receive(x: i64);
out("x=", x);
exit go with();
"#;
        let p = rscel_parser::parse_program(src, 0);
        let env = TypeEnv::build(&p.program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"), "注解优先，不被入边覆盖");
        assert!(env.receive_type_conflicts(&p.program).is_empty(), "闸门 ②");
    }

    /// 闸门 ③：`jump loop` 按位置刷新**本 Cell** 形参（§9.2），不是入边 ⇒ 它写下的类型
    /// 不参与冲突判定。摘掉 `in_edges` 里那句 `kind == Loop` 的跳过，这一格立刻红
    /// （`w.x` 会同时收到 `i64`（main 那条边）与 `String`（loop 那条），报一条假冲突）。
    #[test]
    fn jump_loop_is_not_an_in_edge_so_it_cannot_conflict() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell w;
receive(x);
let c = 1i64;
if c > 0 { jump loop w go with("s".to_string() -> x); }
out("x=", x);
exit go with();
"#;
        let p = rscel_parser::parse_program(src, 0);
        let env = TypeEnv::build(&p.program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
        assert!(env.receive_type_conflicts(&p.program).is_empty(), "闸门 ③");
    }

    /// 闸门 ④：多包键 `g1.W1.A` 的类型来自**兄弟实例的输出契约**（S4 late binding），
    /// 不是入边实参 ⇒ 不拖进这张表。这一格里 `main.A` 有两条**类型不同**的裸键入边，
    /// 摘掉 `receive_type_conflicts` 里那句 `key.pkg.is_some()` 的跳过就会报一条假冲突。
    ///
    /// 顺带记一笔既有口径（不是本批动的）：裸键入边在不动点圈里跑、`multi_pkg_types` 在圈
    /// **之后**才跑，所以槽位可能被裸键入边先占住（下面那条 `Some("String")`）——
    /// 这种"既写多包键又收裸键入边"的程序本身就在 E041 的射程里，本批不碰它。
    #[test]
    fn multi_pkg_key_is_left_to_the_sibling_contract() {
        let src = r#"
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
exit go with();

cell c;
receive();
jump main go with(7i64 -> A);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
        let p = rscel_parser::parse_program(src, 0);
        let env = TypeEnv::build(&p.program);
        assert_eq!(env.declared_type("main", "A"), Some("String"));
        assert!(env.receive_type_conflicts(&p.program).is_empty(), "闸门 ④");
        // 反面：证据确实存在（两条裸键入边、类型不同），只是这个键不看它们。
        let main = p.program.cell("main").expect("cell main");
        assert_eq!(env.in_edges(&p.program, main, "A").len(), 2);
    }

    /// 可靠性闸门（本批自己加的，不在 P1-28 条目里）：近似证据不指控合法程序。
    ///
    /// `1 + items.len() + 0` 走的是 [`operator_type`] 那条**按运算符猜**的规则 ⇒ 推成 `i64`，
    /// 而 Rust 里两个字面量都跟着 `usize` 走、整段真类型是 `usize`，与另一条边
    /// `items.len()`（Exact `usize`）**完全一致**，生成物也编得过。少了 `Resolve::Approx`
    /// 这一层，这一格会被判成矛盾（改前的 `build` 退 0，改后反而退 1 = 倒退）。
    ///
    /// 写这一侧时**别**省掉尾巴那个 `+ 0`：`1 + items.len()` 以 `.len()` 收尾，会先被
    /// 规则 6b 认成 Exact `usize`（答案碰巧对），近似那一支根本轮不到，这一格就变成假绿。
    #[test]
    fn approximate_operator_evidence_never_accuses_a_legal_program() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump w go with(items.len() -> x);
jump w go with(1 + items.len() + 0 -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let p = rscel_parser::parse_program(src, 0);
        let env = TypeEnv::build(&p.program);
        assert_eq!(env.declared_type("w", "x"), Some("usize"), "第一条边（Exact）签下槽位");
        assert!(env.receive_type_conflicts(&p.program).is_empty(), "近似的那一侧不作证据");
        // 反面：`in_edges` 确实**看见了**两条边，只是把近似那条滤掉了 ——
        // 不然这一格会被"根本没扫到第二条边"顶掉（假绿）。
        let w = p.program.cell("w").expect("cell w");
        let sides = env.in_edges(&p.program, w, "x");
        assert_eq!(sides.len(), 2, "{:?}", sides.iter().map(|e| (&e.ty, e.exact)).collect::<Vec<_>>());
        assert!(sides[0].exact && !sides[1].exact, "第二条才是近似的那一侧");
        assert_eq!(sides[1].ty, "i64");
    }

    /// over 元素槽位（§7.1）也是一条入边，所以它也能与显式实参那一侧撞上。
    #[test]
    fn over_element_slot_is_an_in_edge_and_can_conflict() {
        let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell b;
receive();
jump w go with("s".to_string() -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let c = conflicts(src);
        let (key, win, others) = one(&c);
        assert_eq!(key, "x");
        assert_eq!(win, "i64");
        assert_eq!(others, vec!["String".to_string()]);
        assert!(c[0].winner.via_over, "签名采用的那一侧正是 over 元素槽位");
        assert!(!c[0].others[0].via_over);
        assert!(c[0].winner.origin().contains("over 集合"), "{}", c[0].winner.origin());
    }

    /// 推不出的那一侧**不是**冲突证据：那一格归 codegen 的"无法确定类型"分支
    /// （`compile_error!` → `build` 退 2），两边各报各的，别把"不知道"说成"矛盾"。
    #[test]
    fn an_underivable_edge_is_not_a_conflict() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell b;
receive();
jump w go with(mystery_call() -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let p = rscel_parser::parse_program(src, 0);
        let env = TypeEnv::build(&p.program);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
        assert!(env.receive_type_conflicts(&p.program).is_empty());
        let w = p.program.cell("w").expect("cell w");
        assert_eq!(env.in_edges(&p.program, w, "x").len(), 1, "推不出的边不进证据表");
    }

    /// 类型文本的比较口径：空白与 `&` 后面的生命周期都不构成"两个类型"。
    ///
    /// 少剥生命周期这一层会把 `jump w go with("s" -> x)`（推成 `&'static str`）与另一条
    /// 推出 `&str` 的边判成矛盾，而 Rust 的协变让那两侧其实是同一个类型。
    #[test]
    fn type_text_comparison_ignores_whitespace_and_lifetimes() {
        assert_eq!(norm_ty("Vec< i64 >"), norm_ty("Vec<i64>"));
        assert_eq!(norm_ty("&'static str"), norm_ty("&str"));
        assert_eq!(norm_ty("&'a mut i64"), norm_ty("&mut i64"));
        assert_ne!(norm_ty("Vec<i64>"), norm_ty("Vec<String>"));
        assert_ne!(norm_ty("&str"), norm_ty("String"));

        // 程序级：两个块的注解只差空格（`Vec< i64 >` vs `Vec<i64>`），不是矛盾。
        let src = r#"
cell main;
receive();
let n = 3i64;
let m = 4i64;
if n > 0 { let v: Vec< i64 > = Vec::new(); jump w go with(v -> x); }
if m > 0 { let v: Vec<i64> = vec![1i64]; jump w go with(v -> x); }
exit go with();

cell w;
receive(x);
out("n=", x.len());
exit go with();
"#;
        assert!(conflicts(src).is_empty(), "只差空白的注解是同一个类型");
    }

    /// 三条边、两种类型 ⇒ **一个**键一条冲突（不是每条边一条），落败各侧都列出来。
    #[test]
    fn three_edges_with_two_types_report_one_conflict() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell b;
receive();
jump w go with("s".to_string() -> x);
jump w go with(8i64 -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let c = conflicts(src);
        let (key, win, others) = one(&c);
        assert_eq!(key, "x");
        assert_eq!(win, "i64");
        assert_eq!(others, vec!["String".to_string()], "第三条边与签名同型，不进落败名单");
        assert_eq!(c[0].distinct_types(), vec!["i64", "String"]);
    }

    /// 三种类型 ⇒ 一条冲突里列出三种（`distinct_types` 去重按首次出现顺序）。
    #[test]
    fn three_different_types_are_all_listed() {
        let src = r#"
cell main;
receive();
jump w go with(7i64 -> x);
exit go with();

cell b;
receive();
jump w go with("s".to_string() -> x);
jump w go with(0.5f64 -> x);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let c = conflicts(src);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].distinct_types(), vec!["i64", "String", "f64"]);
        assert_eq!(c[0].others.len(), 2);
    }

    /// 两个键各自冲突 ⇒ 两条诊断（一个键一条，不是一条边一条）。
    #[test]
    fn conflicts_are_reported_per_key_not_per_edge() {
        let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { jump w go with(7i64 -> x, 1.5f64 -> y); }
if n > 1 { jump w go with("s".to_string() -> x, true -> y); }
exit go with();

cell w;
receive(x, y);
out("x=", x);
exit go with();
"#;
        let c = conflicts(src);
        assert_eq!(c.len(), 2, "{:?}", c.iter().map(|k| (&k.key, k.distinct_types())).collect::<Vec<_>>());
        let keys: Vec<&str> = c.iter().map(|k| k.key.as_str()).collect();
        assert_eq!(keys, vec!["x", "y"], "按 receive 的书写顺序");
    }

    /// `winner` 必须是**签名真的采用**的那一侧，不能一律取"源文本顺序第一条"。
    ///
    /// 这一格专门造出两者的差别：`cell a` 那条边在不动点第 1 轮推不出（它引用的 `v`
    /// 要等 `cell c` 那条边先落地），第 2 轮才推得出 `String`，而槽位早被 `cell b` 的
    /// `i64` 占住了 ⇒ 生成物签的是 `i64`，可源文本顺序里 `a` 在 `b` 前面。
    /// 按"第一条"报会把"签名用的是 String"这句假话写进诊断。
    #[test]
    fn the_winner_is_the_side_the_signature_actually_uses() {
        let src = r#"
cell a;
receive(v);
jump w go with(v -> x);
exit go with();

cell b;
receive();
jump w go with(7i64 -> x);
exit go with();

cell c;
receive();
jump a go with("s".to_string() -> v);
exit go with();

cell w;
receive(x);
out("x=", x);
exit go with();
"#;
        let p = rscel_parser::parse_program(src, 0);
        assert!(!p.has_errors(), "{:#?}", p.diagnostics);
        let env = TypeEnv::build(&p.program);
        let c = env.receive_type_conflicts(&p.program);
        assert_eq!(c.len(), 1);
        assert_eq!(env.declared_type("w", "x"), Some("i64"));
        assert_eq!(c[0].winner.ty, "i64", "winner = 签名采用的那一侧");
        assert_eq!(c[0].winner.src_cell, "b", "而不是源文本顺序里靠前的 a");
        assert_eq!(c[0].others.len(), 1);
        assert_eq!(c[0].others[0].src_cell, "a");
        // 证据表本身仍是源文本顺序（a 在前）—— 顺序没被 winner 的挑选改动。
        let w = p.program.cell("w").expect("cell w");
        let sides = env.in_edges(&p.program, w, "x");
        assert_eq!(sides.iter().map(|e| e.src_cell.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    }
}
