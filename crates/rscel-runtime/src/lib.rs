//! # rscel-runtime —— RSupercell 运行时（批次 2 / 选型 S1）
//!
//! 零外部依赖的运行时模板（`Packet` + `Group` + `Semaphore` + 自研 executor）。
//!
//! ## 模块
//!
//! - [`packet`]：`VarHandle` + `Packet` + `From` impls（§13.1，B1 修法）；
//! - [`executor`]：多线程 worker 池 + `RawWaker` vtable（§13，S1）；
//! - [`semaphore`]：计数信号量 + async 友好（§6.2 / D4）；
//! - [`group`]：任务组（D4 增量回收 + B12 `spawn_owned` 修法）。
//!
//! ## 与 gen 路径的关系（S2）
//!
//! §1 选型 S2 决定 gen 主路径走类型化调用约定（不依赖本 crate 的 `Packet`）。本 crate
//! 今天是**运行时测试用的参考实现**：`--dyn-packets` 后端从未落地（该 flag 在 CLI 里零命中），
//! 也没有任何 crate 依赖本 crate，只有 `crates/rscel-runtime/tests/` 用它。
//! 类型擦除路线实测比类型化慢 69–89 倍，已由 S2 否决，所以主路径上不会有它的调用方。

#![deny(unsafe_op_in_unsafe_fn)]
// Packet/VarHandle/TaskSlot/Waker 全部使用 unsafe，文档化安全保证。

pub mod executor;
pub mod group;
pub mod packet;
pub mod semaphore;

pub use executor::{Executor, JoinHandle};
pub use group::{Group, GroupInner};
pub use packet::{KeyIdx, Packet, VarHandle, VarKind};
pub use semaphore::{OwnedSemaphorePermit, Semaphore, SemaphorePermit};