//! 在后台慢慢做、边做边送结果的事。

use crate::core::wakeup::{WakeupSender, WakingSender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

/// 正在后台做的一件事。丢掉它，工作就停下来，已经送出的结果也不要了。
pub struct Task<T> {
    results: Receiver<T>,
    is_cancelled: Arc<AtomicBool>,
}

impl<T> Task<T> {
    pub(in crate::kernel::services::adapters) fn new(
        wakeup: Option<WakeupSender>,
    ) -> (Self, Reporter<T>) {
        let (sender, results) = channel();
        let is_cancelled = Arc::new(AtomicBool::new(false));
        let reporter = Reporter {
            results: WakingSender::new(sender, wakeup),
            is_cancelled: is_cancelled.clone(),
        };
        let task = Self {
            results,
            is_cancelled,
        };
        (task, reporter)
    }

    /// 上次之后送来的结果。
    pub fn results(&self) -> impl Iterator<Item = T> + '_ {
        self.results.try_iter()
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.is_cancelled.store(true, Ordering::Relaxed);
    }
}

/// 后台这一头。
pub struct Reporter<T> {
    results: WakingSender<T>,
    is_cancelled: Arc<AtomicBool>,
}

impl<T> Reporter<T> {
    /// 已经没人要结果了，不用再做下去。
    pub fn is_cancelled(&self) -> bool {
        self.is_cancelled.load(Ordering::Relaxed)
    }

    pub fn send(&self, result: T) {
        self.results.send(result);
    }
}
