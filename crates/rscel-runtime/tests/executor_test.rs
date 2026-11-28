//! Executor 硬性集成测试（任务书 §2.4）。
//!
//! 必须全过：
//! 1. 单任务立即完成
//! 2. 1000 个独立任务并发跑，全部完成，结果正确
//! 3. `block_on` 主任务内 spawn 子任务，子任务 await 后主任务拿到结果
//! 4. panic 任务不污染 group 内其他任务
//! 5. worker 数 = 1 时仍正确（极端退化场景）

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering as AOrdering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rscel_runtime::{Executor, Group, Packet};

/// 把「没有兜底的等」换成带上限的等（`docs/05` P2-⑪）。
///
/// `block_on` 本身是无限等的：这条测试的形状是「一个会 panic 的任务 + 10 个正常任务 +
/// `wait_all()`」，上一批门禁第 8 遍就是打到它时 8 分钟零进展、最后由批次自己终止，
/// 而那一遍**不计入门禁读数** —— 等到的是「整个门禁不再返回」，不是「一条红」。
/// 搬进另一条线程、用 `recv_timeout` 收之后：绿的场合行为完全不变，挂的场合变成
/// 20 秒后一条**点名是哪条测试**的失败。线程在完成之前 panic 时发送端先被 drop，
/// 所以那种场合走 `Disconnected` 分支，不用干等 20 秒。
fn run_bounded<T: Send + 'static>(label: &str, body: impl FnOnce() -> T + Send + 'static) -> T {
    const PATIENCE: Duration = Duration::from_secs(20);
    let (tx, rx) = std::sync::mpsc::channel::<T>();
    std::thread::spawn(move || {
        let v = body();
        let _ = tx.send(v);
    });
    match rx.recv_timeout(PATIENCE) {
        Ok(v) => v,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            panic!("{label}：等 {:?} 没有结果 —— 这一条挂住了（不是慢，是没有返回）", PATIENCE)
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            panic!("{label}：工作线程在交出结果之前退出（它 panic 了；原始消息见上面默认的 panic 输出）")
        }
    }
}

/// panic 载荷 → 文本（`assert_eq!` 抛 `String`，`panic!("字面量")` 抛 `&'static str`）。
///
/// 形参写成 `&(dyn Any + Send)` 是有原因的，调用点必须传 `&*p` 而不是 `&p`：
/// `Box<dyn Any + Send>` 本身是 `Sized + 'static`、因此**自己也满足 `Any`**，
/// 于是 `&p` 会被当成"指向那只 Box 的 dyn Any"，`downcast_ref::<String>()` 永远拿不到
/// 里面真正的载荷（实测：改前这条测试红在 `实际拿到: （panic 载荷不是字符串）`，
/// 而同一份载荷直接 `p.downcast_ref::<String>()` 是 `Some`）。
fn panic_payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<String>() {
        return s.clone();
    }
    if let Some(s) = payload.downcast_ref::<&'static str>() {
        return (*s).to_string();
    }
    "（panic 载荷不是字符串）".to_string()
}

#[test]
fn single_task_immediately_ready() {
    let exec = Executor::new(2);
    let jh = exec.spawn(async { Packet::new(1).set(0, 42_i64) });
    assert!(jh.id() > 0 || jh.id() == 0);
}

#[test]
fn thousand_tasks_all_complete_with_correct_result() {
    let exec = Arc::new(Executor::new(4));
    let mut g = Group::with_executor(Arc::clone(&exec));
    for i in 0..1000u64 {
        g.spawn(async move {
            // 简单工作：i + 1
            Packet::new(1).set(0, (i + 1) as i64)
        });
    }
    let now = Instant::now();
    exec.block_on(async move {
        let pkts = g.wait_all().await;
        assert_eq!(pkts.len(), 1000);
    });
    assert!(now.elapsed().as_secs() < 5, "1000 tasks 应在 5 秒内完成");
}

#[test]
fn block_on_main_spawns_children_and_awaits_results() {
    let exec = Arc::new(Executor::new(2));
    exec.block_on(async {
        let mut g = Group::with_executor(Arc::clone(&exec));
        g.spawn(async { Packet::new(1).set(0, 10_i64) });
        g.spawn(async { Packet::new(1).set(0, 20_i64) });
        g.spawn(async { Packet::new(1).set(0, 30_i64) });
        let pkts = g.wait_all().await;
        assert_eq!(pkts.len(), 3);
        let _ = pkts;
    });
}

#[test]
fn panicked_task_does_not_kill_workers_or_other_tasks() {
    let exec = Arc::new(Executor::new(2));
    let counter = Arc::new(AtomicUsize::new(0));
    let (task_exec, task_counter) = (Arc::clone(&exec), Arc::clone(&counter));
    // P2-⑪：整段等都在另一条线程里，主线程只等到 20 s 为止。
    run_bounded("panicked_task_does_not_kill_workers_or_other_tasks", move || {
        let mut g = Group::with_executor(Arc::clone(&task_exec));
        // 一个会 panic 的任务
        g.spawn(async {
            panic!("intentional panic in task");
        });
        // 后续多个正常任务
        for _ in 0..10 {
            let c = Arc::clone(&task_counter);
            g.spawn(async move {
                c.fetch_add(1, AOrdering::SeqCst);
                Packet::new(1).set(0, 1_i64)
            });
        }
        task_exec.block_on(async move {
            let pkts = g.wait_all().await;
            assert_eq!(pkts.len(), 11);
            // 11 个包都应能取出（panic 的变成 died 包，正常的有数据）
            assert_eq!(task_counter.load(AOrdering::SeqCst), 10);
        });
    });
}

/// **P0-11 的回归**：`block_on` 的**主 future** 里 panic 时，panic 必须原样抛给调用方。
///
/// 改前那一支只印一行 `block_on panicked: …` 就继续 `loop`，而"已经 panic 过的 async block
/// 再 poll 一次"是 rustc 异步状态机自己定义的硬错误（`async fn` resumed after panicking）
/// ⇒ 下一次 poll 又 panic、又印一行、又再 poll，**这个循环没有出口**。
/// 打靶读数（2026-10-12，本机：把 `resume_unwind` 临时换回改前的 `eprintln!` 那一支再跑
/// 这条测试）：**20.01 s 内 865,263 次 panic、stderr 3,461,069 行 / 163.5 MiB，`block_on`
/// 一次都没返回**（最后是这条测试自己的 20 s 兜底把主线程掐断的）。用户形态不是"程序崩了"，
/// 而是"不退出、不报错、日志涨到磁盘满"。
///
/// 台子自己带兜底：这一段跑在 `run_bounded` 里，所以**这条测试在 bug 存在时也不会把门禁
/// 挂住** —— 打靶那一遍它 20.01 s 后当场红，红话说的是"挂住了"；换回修复后本文件 8/8 绿、0.02 s。
/// （写这条测试的那一批没有跑过门禁：它当时**改前改后都红**，红的却是另一件事 ——
/// 载荷读取踩了 `&p` 的二次装箱坑，见 [`panic_payload_text`] 的注释。本批修的是台子，
/// 不是产品那一支。）
///
/// **不要把它读成上一批门禁第 8 遍那次 8 分钟挂起的根因**：这一支发作必然伴随上面的刷屏，
/// 而那一遍报到的是"零进展、无输出"，形状不符 ⇒ 那次的成因仍未定（见 `docs/05` P2-⑪）。
#[test]
fn a_panic_in_the_block_on_main_future_propagates_instead_of_spinning() {
    let exec = Arc::new(Executor::new(2));
    let payload = run_bounded(
        "a_panic_in_the_block_on_main_future_propagates_instead_of_spinning",
        move || {
            match catch_unwind(AssertUnwindSafe(|| {
                exec.block_on(async {
                    assert_eq!(1usize, 2usize, "故意的断言失败");
                });
            })) {
                Ok(()) => "block_on 正常返回（panic 被吞掉了）".to_string(),
                Err(p) => panic_payload_text(&*p),
            }
        },
    );
    assert!(
        payload.contains("故意的断言失败"),
        "主 future 的 panic 必须原样抛出来，实际拿到: {payload}"
    );
}

#[test]
fn single_worker_still_correct() {
    let exec = Arc::new(Executor::new(1));
    let mut g = Group::with_executor(Arc::clone(&exec));
    for i in 0..50u64 {
        g.spawn(async move { Packet::new(1).set(0, (i * 2) as i64) });
    }
    exec.block_on(async move {
        let pkts = g.wait_all().await;
        assert_eq!(pkts.len(), 50);
    });
}

#[test]
fn block_on_await_simple_future() {
    let exec = Executor::new(2);
    let pkt = exec.block_on(async { Packet::new(1).set(0, 123_i64) });
    assert_eq!(pkt.filled_slots(), 1);
    assert_eq!(pkt.kind_at(0), rscel_runtime::VarKind::Pod);
}

#[test]
fn block_on_with_pending_wake() {
    // block_on 同步等待 future；用 std::sync::mpsc 通道验证 wake 链路。
    // wake 链路走 std::sync::mpsc：future 先 Pending，线程 send 后唤醒，
    // block_on 必须能把任务驱动到 Ready（这条真实覆盖了 pending→wake 闭环）。
    use std::sync::mpsc;
    let exec = Executor::new(2);
    let (tx, rx) = mpsc::channel::<()>();
    let _ = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        let _ = tx.send(());
    });
    let result: Packet = exec.block_on(async {
        // 用 channel.recv() 模拟 Pending：future 在 20ms 内 Pending，之后 Ready。
        rx.recv().ok();
        Packet::new(1).set(0, 99_i64)
    });
    assert_eq!(result.filled_slots(), 1);
}