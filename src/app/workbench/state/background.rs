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

    /// 要等网络或者外部命令的，放在单独的线程里：退出时会等线程池做完，不能让它等这些。
    /// `job` 可以陆续送回好几个结果。
    pub(in crate::app::workbench) fn detach(
        &self,
        job: impl FnOnce(&WakingSender<T>) + Send + 'static,
    ) {
        let finished = self.finished_tx.clone();
        std::thread::spawn(move || job(&finished));
    }

    /// 上次之后算完的结果。
    pub(in crate::app::workbench) fn finished(&self) -> impl Iterator<Item = T> + '_ {
        self.finished.try_iter()
    }
}
