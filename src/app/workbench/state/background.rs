//! 在后台线程算东西，算完叫醒主循环来取。

use crate::core::wakeup::WakeupSender;
use std::sync::mpsc::{channel, Receiver, Sender};
use tokio::runtime::Handle;

pub(in crate::app::workbench) struct Background<T> {
    finished: Receiver<T>,
    finished_tx: Sender<T>,
    executor: Handle,
    wakeup: Option<WakeupSender>,
}

impl<T: Send + 'static> Background<T> {
    pub(in crate::app::workbench) fn new(executor: Handle, wakeup: Option<WakeupSender>) -> Self {
        let (finished_tx, finished) = channel();
        Self {
            finished,
            finished_tx,
            executor,
            wakeup,
        }
    }

    pub(in crate::app::workbench) fn spawn(&self, job: impl FnOnce() -> T + Send + 'static) {
        let finished = self.finished_tx.clone();
        let wakeup = self.wakeup.clone();
        self.executor.spawn_blocking(move || {
            // 发不出去说明程序正在退出，结果没人要了。
            if finished.send(job()).is_ok() {
                if let Some(wakeup) = wakeup {
                    wakeup.wake();
                }
            }
        });
    }

    /// 上次之后算完的结果。
    pub(in crate::app::workbench) fn finished(&self) -> impl Iterator<Item = T> + '_ {
        self.finished.try_iter()
    }
}
