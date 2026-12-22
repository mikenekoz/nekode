//! 在后台线程算东西，算完叫醒主循环来取。

use crate::core::wakeup::{WakeupSender, WakingSender};
use std::sync::mpsc::{channel, Receiver};
use tokio::runtime::Handle;

pub(in crate::app::workbench) struct Background<T> {
    finished: Receiver<T>,
    finished_tx: WakingSender<T>,
    executor: Handle,
}

impl<T: Send + 'static> Background<T> {
    pub(in crate::app::workbench) fn new(executor: Handle, wakeup: Option<WakeupSender>) -> Self {
        let (finished_tx, finished) = channel();
        Self {
            finished,
            finished_tx: WakingSender::new(finished_tx, wakeup),
            executor,
        }
    }

    pub(in crate::app::workbench) fn spawn(&self, job: impl FnOnce() -> T + Send + 'static) {
        let finished = self.finished_tx.clone();
        self.executor.spawn_blocking(move || finished.send(job()));
    }

    /// 上次之后算完的结果。
    pub(in crate::app::workbench) fn finished(&self) -> impl Iterator<Item = T> + '_ {
        self.finished.try_iter()
    }
}
