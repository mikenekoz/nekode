//! 看历史上的某次提交：另开一个窗口，工作区是那次提交的一份拷贝。
//!
//! 知道改了哪些文件就打开，先看改动；全部代码在后面慢慢抄，仓库大的话还要先下载。
//!
//! 原来的窗口留在后面，没保存的修改、光标都不动，看完了接着用。批注只有一份，跟着人走。

use super::state::Background;
use super::{watch, Workbench};
use crate::core::isolate::isolate;
use crate::core::wakeup::WakeupSender;
use crate::core::Command;
use crate::kernel::effect::Destination;
use crate::kernel::notes::Side;
use crate::kernel::services::adapters::{
    settings, AppMessage, AsyncRuntime, CopyStep, FileWatcherService, Snapshot,
};
use crate::kernel::Action as KernelAction;
use rustc_hash::FxHashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::runtime::Handle;

/// 拷贝放在缓存目录的这个文件夹里。
const STORE: &str = "commits";
/// 提示里最多写出名字的这么多个字。
const MAX_SHOWN: usize = 32;

/// 那次提交的全部代码到齐了没有。
pub(super) enum Code {
    Ready,
    /// 抄到哪一步了。
    Copying(String),
    /// 为什么没抄成。
    Failed(String),
}

/// 抄好的代码：锁，和对它的监视。
type Copied = (Option<File>, Option<FileWatcherService>);

/// 后台送来的消息。
enum News {
    /// 第几次要看的那次提交，准备好了没有。
    Opened(u64, Box<Result<Snapshot, String>>),
    Step(CopyStep),
    Copied(Box<Result<Copied, String>>),
    /// 没等拷贝，直接从 git 里读的文件。
    Read(PathBuf, Option<String>),
}

pub(super) struct CommitWindow {
    /// 这个窗口看的是哪次提交；平时没有。
    pub(super) snapshot: Option<Arc<Snapshot>>,
    pub(super) code: Code,
    /// 拿着这把锁，别的 nekode 就不会把这份拷贝当作旧的删掉。
    _in_use: Option<File>,
    /// 正在准备打开哪次提交。
    pub(super) opening: Option<String>,
    /// 准备好了，等主循环换过去。
    pub(super) opened: Option<Arc<Snapshot>>,
    /// 换了窗口之后去哪里；没有就看改动。
    then: Option<Destination>,
    /// 原来的窗口里改了还没保存的文件。
    pub(super) unsaved_behind: FxHashSet<PathBuf>,
    /// 一共要过几次。后来又要看别的，前面的就不算了。
    asked: u64,
    background: Background<News>,
}

impl CommitWindow {
    pub(super) fn new(
        snapshot: Option<Arc<Snapshot>>,
        executor: Handle,
        wakeup: Option<WakeupSender>,
    ) -> Self {
        Self {
            code: match snapshot {
                // 先看看缺不缺，要不要下载。
                Some(_) => Code::Copying("Preparing code…".to_string()),
                None => Code::Ready,
            },
            _in_use: None,
            snapshot,
            opening: None,
            opened: None,
            then: None,
            unsaved_behind: FxHashSet::default(),
            asked: 0,
            background: Background::new(executor, wakeup),
        }
    }

    pub(super) fn has_code(&self) -> bool {
        matches!(self.code, Code::Ready)
    }

    /// 代码还没到齐时，给用户看的说明。
    pub(super) fn why_no_code(&self) -> Option<String> {
        match &self.code {
            Code::Ready => None,
            Code::Copying(step) => Some(format!("Not all code is here yet: {step}")),
            Code::Failed(reason) => Some(reason.clone()),
        }
    }
}

impl Drop for CommitWindow {
    fn drop(&mut self) {
        // 不看了就不用再下载。
        if let Some(snapshot) = &self.snapshot {
            snapshot.job.stop();
        }
    }
}

fn describe(step: CopyStep) -> String {
    match step {
        CopyStep::Downloading(None) => "Downloading code…".to_string(),
        CopyStep::Downloading(Some(percent)) => format!("Downloading code {percent}%"),
        CopyStep::Writing => "Copying code…".to_string(),
    }
}

impl Workbench {
    /// 看某次提交；`name` 是哈希、分支、标签或者 `HEAD~2` 这样的写法。在后台准备，好了才换过去。
    pub fn review_commit(&mut self, name: String, then: Option<Destination>) {
        let Some(store) = settings::app_cache_dir().map(|dir| dir.join(STORE)) else {
            self.notify("There is no cache folder to put the commit in".to_string());
            return;
        };
        let state = self.store.state();
        let workspace = state.viewing.as_ref().map(|viewing| &viewing.workspace);
        let workspace = workspace.unwrap_or(&state.workspace_root).clone();
        let commit = &mut self.commit;
        commit.asked += 1;
        commit.then = then;
        // 写全了的哈希太长。
        commit.opening = Some(name.chars().take(MAX_SHOWN).collect());
        let asked = commit.asked;
        commit.background.detach(move |news| {
            let opened = isolate(|| Snapshot::open(&workspace, &name, &store));
            let failed = || Err(format!("Could not open {name}"));
            let opened = Box::new(opened.unwrap_or_else(failed));
            news.send(News::Opened(asked, opened));
        });
    }

    /// 后台送来了什么。返回画面有没有变。
    pub(super) fn poll_commit(&mut self) -> bool {
        let news: Vec<News> = self.commit.background.finished().collect();
        let changed = !news.is_empty();
        for news in news {
            match news {
                News::Opened(asked, _) if asked != self.commit.asked => {}
                News::Opened(_, opened) => {
                    self.commit.opening = None;
                    match *opened {
                        Ok(snapshot) => self.commit.opened = Some(Arc::new(snapshot)),
                        Err(reason) => self.notify(reason),
                    }
                }
                News::Step(step) => self.commit.code = Code::Copying(describe(step)),
                News::Copied(copied) => match *copied {
                    Ok(copied) => self.use_copied(copied),
                    Err(reason) => {
                        self.commit.code = Code::Failed(reason.clone());
                        self.notify(reason);
                    }
                },
                News::Read(path, Some(content)) => {
                    self.handle_message(AppMessage::FileLoaded { path, content });
                }
                News::Read(path, None) => {
                    let reason = "it is not text, or it is not in this commit";
                    self.notify_failure("open", &path, reason);
                }
            }
        }
        changed
    }

    /// 在后台把全部代码抄出来。
    fn copy_code(&mut self) {
        let Some(snapshot) = self.commit.snapshot.clone() else {
            return;
        };
        self.commit.background.detach(move |news| {
            let copied = isolate(|| snapshot.copy(|step| news.send(News::Step(step))));
            let copied = copied.unwrap_or_else(|| Err("Could not copy the code".to_string()));
            let is_copied = copied.is_ok();
            // 文件夹很多时，监视它们也要一会儿。
            let copied = copied.map(|in_use| (in_use, watch(&snapshot.copied_workspace)));
            news.send(News::Copied(Box::new(copied)));
            if is_copied {
                snapshot.remove_old();
            }
        });
    }

    /// 代码到齐了：文件树读出来，语言服务器也可以启动了。
    fn use_copied(&mut self, (in_use, watcher): Copied) {
        self.commit.code = Code::Ready;
        self.commit._in_use = in_use;
        self.file_watcher = watcher;
        // 已经打开的文件也要开始监视。
        let version = self.store.state().editor.open_paths_version;
        self.lsp_sync.file_watcher_open_paths_version = version.wrapping_sub(1);
        let root = self.store.state().workspace_root.clone();
        let path = root.clone();
        self.dispatch_kernel(KernelAction::ExplorerDirChanged { path });
        // 趁着在看改动，先把语言服务器准备好。
        if let Some(snapshot) = self.commit.snapshot.clone() {
            let changed = snapshot
                .changes
                .iter()
                .filter(|change| change.after.is_some());
            let changed = changed.map(|change| snapshot.root.join(&change.path));
            let changed: Vec<PathBuf> = changed.filter(|path| path.starts_with(&root)).collect();
            self.with_lsp(|lsp| lsp.prepare(changed.iter().map(PathBuf::as_path)));
        }
    }

    /// 拷贝还没好时，那次提交里的文件直接从 git 里读。返回是不是这样。
    pub(super) fn read_from_commit(&mut self, path: &Path) -> bool {
        let Some(snapshot) = self.commit.snapshot.clone() else {
            return false;
        };
        if self.commit.has_code() || !path.starts_with(&snapshot.root) {
            return false;
        }
        let path = path.to_path_buf();
        self.commit.background.detach(move |news| {
            let text = snapshot.text_after(&path);
            news.send(News::Read(path, text));
        });
        true
    }

    /// 重新打开正在看的提交，返回看的是不是历史提交。
    pub(super) fn reopen_commit(&mut self) -> bool {
        let hash = self.commit.snapshot.as_ref();
        let Some(hash) = hash.map(|snapshot| snapshot.commit.hash.clone()) else {
            return false;
        };
        self.review_commit(hash, None);
        true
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
        next.copy_code();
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
        self.run_command(Command::Quit);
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
