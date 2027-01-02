//! 后台线程与界面之间的唤醒通道。
//!
//! 队列事件、编码器检测、ffprobe 探测、帧预览与源目录扫描都在后台线程完成，结果经通道
//! 回到界面。后台把结果送进通道后调用 [`wake`]，界面在下一帧的 [`Engine::drain`] 开头调用
//! [`clear`] 复位合并标记，替代过去 100ms/200ms 的定时轮询重绘。
//!
//! 合并标记避免一串事件触发一串重绘：标记已置位时不再重复唤醒，界面读走结果后复位。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use cpui::Waker;

#[derive(Default)]
pub(crate) struct Notifier {
    waker: Mutex<Option<Waker>>,
    /// 已有一次唤醒在路上，界面还没开始收集结果。
    pending: AtomicBool,
}

impl Notifier {
    /// 界面每帧把 cpui 的唤醒句柄交进来。
    pub(crate) fn set_waker(&self, waker: Waker) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
    }

    /// 后台线程：结果已经送进通道，唤醒界面来读取。
    pub(crate) fn wake(&self) {
        if self.pending.swap(true, Ordering::SeqCst) {
            return;
        }
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// 界面线程：开始收集后台结果前复位合并标记，之后到达的结果会再次唤醒。
    pub(crate) fn clear(&self) {
        self.pending.store(false, Ordering::SeqCst);
    }
}

fn global() -> &'static Notifier {
    static NOTIFIER: OnceLock<Notifier> = OnceLock::new();
    NOTIFIER.get_or_init(Notifier::default)
}

/// 界面每帧把 cpui 的唤醒句柄交给后台线程。
pub(crate) fn set_waker(waker: Waker) {
    global().set_waker(waker);
}

/// 后台线程：结果已经送进通道，唤醒界面来读取。
pub(crate) fn wake() {
    global().wake();
}

/// 界面线程：开始收集后台结果前复位合并标记。
pub(crate) fn clear() {
    global().clear();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn coalesces_wakes_until_cleared() {
        let notifier = Notifier::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        notifier.set_waker(Waker::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        notifier.wake();
        notifier.wake();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "同一批结果只唤醒一次");
        notifier.clear();
        notifier.wake();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "界面读走结果后恢复唤醒");
    }

    #[test]
    fn wake_without_waker_is_a_no_op() {
        let notifier = Notifier::default();
        notifier.wake();
        notifier.clear();
    }
}
