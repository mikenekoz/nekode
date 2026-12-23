use super::fs_ops;
use super::message::{AppMessage, FileOp};
use super::task::Task;
use crate::core::wakeup::{WakeupSender, WakingSender};
use crate::kernel::editor::{ParseJob, ReloadRequest, TabId};
use crate::kernel::services::adapters::search::{list_files, search_workspace};
use crate::kernel::services::adapters::{Expected, SavedSession, SavedTab, SeenVersion};
use crate::kernel::services::ports::{
    DirEntryInfo, GlobalSearchMessage, LspPositionEncoding, LspResourceOp, LspWorkspaceFileEdit,
};
use crate::models::{should_ignore, Matcher, Revision};
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use tokio::runtime::{Builder, Handle, Runtime};

/// 执行会阻塞的工作，结果以 [`AppMessage`] 送回主循环。
///
/// 丢弃时会等手头的工作做完，所以退出前发起的写盘不会半途而废。
pub struct AsyncRuntime {
    /// 按顺序写盘，连着保存两次时后写完的一定是新的。要在 `runtime` 之前丢弃，写盘的循环才会结束。
    writes: Sender<FileWrite>,
    runtime: Runtime,
    outbox: Outbox,
}

type Outbox = WakingSender<AppMessage>;

struct FileWrite {
    path: PathBuf,
    revision: Revision,
    rope: Rope,
    expected: Expected,
}

fn write_files(writes: Receiver<FileWrite>, outbox: &Outbox) {
    // 每个文件上次存完时的样子；没让写的，还是当时以为的样子，后面排着的也就不会写。
    let mut last: FxHashMap<PathBuf, SeenVersion> = FxHashMap::default();
    for write in writes {
        let expected = match write.expected {
            Expected::Anything => None,
            Expected::Seen(seen) => Some(seen),
            Expected::LastWrite => last.get(&write.path).cloned(),
        };
        if let Some(expected) = expected.filter(|seen| seen.is_outdated(&write.path)) {
            last.insert(write.path.clone(), expected);
            outbox.send(AppMessage::SaveRefused { path: write.path });
            continue;
        }
        let result = fs_ops::write_rope(&write.path, &write.rope);
        let success = result.is_ok();
        if let Err(error) = result {
            send_failure(outbox, FileOp::Save, write.path.clone(), error);
        }
        let left = SeenVersion::now(&write.path);
        last.insert(write.path.clone(), left.clone());
        outbox.send(AppMessage::FileSaved {
            path: write.path,
            success,
            revision: write.revision,
            left,
        });
    }
}

fn send_failure(outbox: &Outbox, op: FileOp, path: PathBuf, error: io::Error) {
    outbox.send(AppMessage::FileOpFailed { op, path, error });
}

impl AsyncRuntime {
    /// `wakeup` 用来在结果送到时叫醒正在等输入的主循环。
    pub fn new(messages: Sender<AppMessage>, wakeup: Option<WakeupSender>) -> io::Result<Self> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let outbox = Outbox::new(messages, wakeup);
        let (writes, queue) = channel();
        let done = outbox.clone();
        runtime.spawn_blocking(move || write_files(queue, &done));
        Ok(Self {
            writes,
            runtime,
            outbox,
        })
    }

    pub fn tokio_handle(&self) -> Handle {
        self.runtime.handle().clone()
    }

    pub fn wakeup(&self) -> Option<WakeupSender> {
        self.outbox.wakeup()
    }

    fn spawn(&self, job: impl FnOnce(&Outbox) + Send + 'static) {
        let outbox = self.outbox.clone();
        self.runtime.spawn_blocking(move || job(&outbox));
    }

    /// 改动 `path`；失败时告诉用户是哪种操作没做成。
    fn change_file(
        &self,
        op: FileOp,
        path: PathBuf,
        change: impl FnOnce(&Path) -> io::Result<AppMessage> + Send + 'static,
    ) {
        self.spawn(move |outbox| match change(&path) {
            Ok(done) => outbox.send(done),
            Err(error) => send_failure(outbox, op, path, error),
        });
    }

    pub fn parse_syntax(&self, tab_id: TabId, job: ParseJob) {
        self.spawn(move |outbox| {
            if let Some(parsed) = job.run() {
                outbox.send(AppMessage::SyntaxParsed { tab_id, parsed });
            }
        });
    }

    pub fn search_workspace(&self, root: PathBuf, matcher: Matcher) -> Task<GlobalSearchMessage> {
        let (task, reporter) = Task::new(self.wakeup());
        self.runtime
            .spawn_blocking(move || search_workspace(&root, &matcher, &reporter));
        task
    }

    pub fn list_files(&self, root: PathBuf) -> Task<Vec<String>> {
        let (task, reporter) = Task::new(self.wakeup());
        self.runtime.spawn_blocking(move || {
            reporter.send(list_files(&root, || reporter.is_cancelled()));
        });
        task
    }

    pub fn load_dir(&self, path: PathBuf) {
        self.spawn(move |outbox| {
            outbox.send(match read_dir(&path) {
                Ok(entries) => AppMessage::DirLoaded { path, entries },
                Err(error) => AppMessage::DirLoadError {
                    path,
                    error: error.to_string(),
                },
            });
        });
    }

    pub fn load_file(&self, path: PathBuf) {
        self.change_file(FileOp::Open, path, |path| {
            Ok(AppMessage::FileLoaded {
                path: path.to_path_buf(),
                content: std::fs::read_to_string(path)?,
            })
        });
    }

    /// 打开文件；没有这个文件也行，存盘时才建。
    pub fn edit_file(&self, path: PathBuf) {
        self.change_file(FileOp::Open, path, |path| {
            let path = path.to_path_buf();
            match std::fs::read_to_string(&path) {
                Ok(content) => Ok(AppMessage::FileLoaded { path, content }),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    Ok(AppMessage::FileMissing { path })
                }
                Err(error) => Err(error),
            }
        });
    }

    /// 把 `rope` 写进另一个文件。
    pub fn save_copy(&self, path: PathBuf, rope: Rope, overwrite: bool) {
        self.change_file(FileOp::Save, path, move |path| {
            if !overwrite && path.exists() {
                let message = "it already exists, :w! overwrites it";
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, message));
            }
            fs_ops::write_rope(path, &rope)?;
            Ok(created(path, false))
        });
    }

    pub fn list_folder(&self, typed: String, path: PathBuf) {
        self.spawn(move |outbox| {
            // 还没写完的路径读不出来很正常，当作里面什么都没有。
            let entries = read_dir(&path).unwrap_or_default();
            outbox.send(AppMessage::FolderListed { typed, entries });
        });
    }

    /// 一次读完再送出去，标签页的顺序才不会乱。
    pub fn load_session(&self, session: SavedSession, storage: PathBuf) {
        self.spawn(move |outbox| {
            let read = |tab: SavedTab| {
                let content = std::fs::read_to_string(&tab.path).ok()?;
                Some((tab, content))
            };
            outbox.send(AppMessage::SessionLoaded {
                tabs: session.tabs.into_iter().filter_map(read).collect(),
                active: session.active,
                storage,
            });
        });
    }

    pub fn reload_file(&self, request: ReloadRequest) {
        self.spawn(move |outbox| {
            outbox.send(match std::fs::read_to_string(&request.path) {
                Ok(content) => AppMessage::FileReloaded { request, content },
                Err(error) => AppMessage::ReloadFailed { request, error },
            });
        });
    }

    /// 磁盘上不是 `expected` 的样子就不写，回一个 [`AppMessage::SaveRefused`]。
    pub fn write_file(&self, path: PathBuf, revision: Revision, rope: Rope, expected: Expected) {
        let write = FileWrite {
            path,
            revision,
            rope,
            expected,
        };
        // 接收端活到自己被丢弃为止，不会失败。
        let _ = self.writes.send(write);
    }

    pub fn create_file(&self, path: PathBuf) {
        self.change_file(FileOp::Create, path, |path| {
            std::fs::File::create_new(path)?;
            let path = path.to_path_buf();
            Ok(AppMessage::FileCreated { path })
        });
    }

    pub fn create_dir(&self, path: PathBuf) {
        self.change_file(FileOp::Create, path, |path| {
            std::fs::create_dir(path)?;
            Ok(created(path, true))
        });
    }

    pub fn rename_path(&self, from: PathBuf, to: PathBuf, overwrite: bool) {
        self.change_file(FileOp::Move, from, move |from| {
            fs_ops::rename(from, &to, overwrite)?;
            let from = from.to_path_buf();
            Ok(AppMessage::PathRenamed { from, to })
        });
    }

    pub fn copy_path(&self, from: PathBuf, to: PathBuf, overwrite: bool) {
        self.change_file(FileOp::Copy, from, move |from| {
            fs_ops::copy(from, &to, overwrite)?;
            let is_dir = std::fs::symlink_metadata(&to)?.is_dir();
            Ok(created(&to, is_dir))
        });
    }

    pub fn delete_path(&self, path: PathBuf) {
        self.change_file(FileOp::Delete, path, |path| {
            fs_ops::remove(path)?;
            Ok(deleted(path))
        });
    }

    /// 执行语言服务器要求的改动。后面的改动可能依赖前面的，所以有一处失败就停下。
    pub fn apply_file_edits(
        &self,
        encoding: LspPositionEncoding,
        resource_ops: Vec<LspResourceOp>,
        edits: Vec<LspWorkspaceFileEdit>,
    ) {
        self.spawn(move |outbox| {
            for op in resource_ops {
                let (kind, path, done) = match &op {
                    LspResourceOp::CreateFile { path, .. } => {
                        (FileOp::Create, path, created(path, false))
                    }
                    LspResourceOp::RenameFile {
                        old_path, new_path, ..
                    } => {
                        let (from, to) = (old_path.clone(), new_path.clone());
                        (FileOp::Move, old_path, AppMessage::PathRenamed { from, to })
                    }
                    LspResourceOp::DeleteFile { path, .. } => (FileOp::Delete, path, deleted(path)),
                };
                if let Err(error) = fs_ops::apply_resource_op(&op) {
                    return send_failure(outbox, kind, path.clone(), error);
                }
                outbox.send(done);
            }
            for LspWorkspaceFileEdit { path, edits, .. } in edits {
                if let Err(error) = fs_ops::apply_text_edits(&path, &edits, encoding) {
                    return send_failure(outbox, FileOp::Edit, path, error);
                }
            }
        });
    }
}

fn created(path: &Path, is_dir: bool) -> AppMessage {
    let path = path.to_path_buf();
    AppMessage::PathCreated { path, is_dir }
}

fn deleted(path: &Path) -> AppMessage {
    let path = path.to_path_buf();
    AppMessage::PathDeleted { path }
}

fn read_dir(path: &Path) -> io::Result<Vec<DirEntryInfo>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if should_ignore(&name) {
            continue;
        }
        if let Ok(kind) = entry.file_type() {
            let is_dir = kind.is_dir();
            entries.push(DirEntryInfo { name, is_dir });
        }
    }
    Ok(entries)
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/runtime/async_runtime.rs"]
mod tests;
