//! 看历史上的某次提交：另开一个窗口，工作区是那次提交的一份拷贝。
//!
//! 原来的窗口留在后面，没保存的修改、光标都不动，看完了接着用。批注只有一份，跟着人走。

use super::state::Background;
use super::Workbench;
use crate::core::isolate::isolate;
use crate::core::wakeup::WakeupSender;
use crate::kernel::effect::Destination;
use crate::kernel::notes::Side;
use crate::kernel::services::adapters::{settings, AsyncRuntime, Snapshot};
use crate::kernel::Action as KernelAction;
use rustc_hash::FxHashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::runtime::Handle;

/// 拷贝放在缓存目录的这个文件夹里。
const STORE: &str = "commits";

/// 提示里最多写出名字的这么多个字。
const MAX_SHOWN: usize = 32;

/// 第几次要的，和准备好了没有。
type Prepared = (u64, Result<Snapshot, String>);

pub(super) struct CommitWindow {
    /// 这个窗口看的是哪次提交；平时没有。
    pub(super) snapshot: Option<Arc<Snapshot>>,
    /// 准备好了，等主循环换过去。
    pub(super) opened: Option<Arc<Snapshot>>,
    /// 换了窗口之后去哪里；没有就看改动。
    then: Option<Destination>,
    /// 原来的窗口里改了还没保存的文件。
    pub(super) unsaved_behind: FxHashSet<PathBuf>,
    /// 一共要过几次。后来又要看别的，前面的就不算了。
    asked: u64,
    background: Background<Prepared>,
}

impl CommitWindow {
    pub(super) fn new(
        snapshot: Option<Arc<Snapshot>>,
        executor: Handle,
        wakeup: Option<WakeupSender>,
    ) -> Self {
        Self {
            snapshot,
            opened: None,
            then: None,
            unsaved_behind: FxHashSet::default(),
            asked: 0,
            background: Background::new(executor, wakeup),
        }
    }
}

impl Workbench {
    /// 看某次提交；`name` 是哈希、分支、标签或者 `HEAD~2` 这样的写法。在后台准备，好了才换过去。
    pub fn review_commit(&mut self, name: String, then: Option<Destination>) {
        let Some(store) = settings::app_cache_dir().map(|dir| dir.join(STORE)) else {
            self.notify("There is no cache folder to put the commit in".to_string());
            return;
        };
        // 写全了的哈希太长。
        let shown: String = name.chars().take(MAX_SHOWN).collect();
        self.dispatch_kernel(KernelAction::ShowInfo(format!("Opening {shown}…")));
        let state = self.store.state();
        let workspace = state.viewing.as_ref().map(|viewing| &viewing.workspace);
        let workspace = workspace.unwrap_or(&state.workspace_root).clone();
        let commit = &mut self.commit;
        commit.asked += 1;
        commit.then = then;
        let asked = commit.asked;
        commit.background.spawn(move || {
            let opened = isolate(|| Snapshot::open(&workspace, &name, &store));
            if matches!(opened, Some(Ok(_))) {
                Snapshot::remove_old(store);
            }
            let failed = || Err(format!("Could not open {name}"));
            (asked, opened.unwrap_or_else(failed))
        });
    }

    /// 要看的提交准备好了没有。返回画面有没有变。
    pub(super) fn poll_commit(&mut self) -> bool {
        let asked = self.commit.asked;
        let prepared = self.commit.background.finished();
        let Some((_, prepared)) = prepared.filter(|(at, _)| *at == asked).last() else {
            return false;
        };
        match prepared {
            Ok(snapshot) => self.commit.opened = Some(Arc::new(snapshot)),
            Err(reason) => self.notify(reason),
        }
        true
    }

    /// 重新打开正在看的提交，返回看的是不是历史提交。
    pub(super) fn reopen_commit(&mut self) -> bool {
        self.commit.opened = self.commit.snapshot.clone();
        self.commit.then = None;
        self.commit.opened.is_some()
    }

    /// 准备好的那次提交的窗口，批注跟着过去。
    pub fn open_commit(&mut self, runtime: AsyncRuntime) -> std::io::Result<Self> {
        let snapshot = self.commit.opened.take();
        let snapshot = snapshot.ok_or(std::io::ErrorKind::NotFound)?;
        let root = snapshot.copied_workspace.clone();
        let mut next = Self::build(&root, Some(snapshot), runtime)?;
        next.commit.unsaved_behind = match self.is_viewing_commit() {
            true => std::mem::take(&mut self.commit.unsaved_behind),
            false => {
                let tabs = self.store.state().editor.pane.tabs.iter();
                let unsaved = tabs.filter(|tab| tab.dirty);
                unsaved.filter_map(|tab| tab.path.clone()).collect()
            }
        };
        next.store.put_notes(self.store.take_notes());
        match self.commit.then.take() {
            Some(there) => next.go_to(there),
            None => next.open_review(),
        }
        Ok(next)
    }

    /// 窗口打不开。留在原来的窗口里，没保存的修改都还在。
    pub fn give_up_commit(&mut self, error: &std::io::Error) {
        self.commit.opened = None;
        self.commit.then = None;
        self.notify(format!("Could not open the commit: {error}"));
    }

    pub fn is_viewing_commit(&self) -> bool {
        self.commit.snapshot.is_some()
    }

    /// 要去的代码在原来的工作区里：离开这个窗口，再去那里。
    pub(super) fn leave_commit_for(&mut self, there: Destination) {
        self.commit.then = Some(there);
        self.run_command(crate::core::Command::Quit);
    }

    /// 看完历史提交回来了，接过它的批注。
    pub fn return_from(&mut self, mut window: Self) {
        self.store.put_notes(window.store.take_notes());
        if let Some(there) = window.commit.then.take() {
            self.go_to(there);
        }
    }

    fn go_to(&mut self, there: Destination) {
        let Destination { path, side, row } = there;
        match side {
            Side::Before => self.show_old_code(path, row),
            Side::Now => {
                self.review.close();
                self.dispatch_kernel(KernelAction::OpenAt { path, line: row });
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/workbench/commit.rs"]
mod tests;
