//! 把某次提交的全部代码抄一份到缓存目录里，好像那时的工作区一样打开着看。
//!
//! 语言服务器只认磁盘上的文件，所以要真的写出来。用户自己的工作区、暂存区和分支都不动。

use super::{git_command, CommittedChange, GitRepo, Job};
use crate::kernel::services::ports::Commit;
use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// 只留最近看过的这么多份，再旧的删掉：里面除了代码，还有语言服务器编译出来的东西，可能很大。
const MAX_KEPT: usize = 5;
/// 这么久没看过的也删掉。
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// 正在看的那份，这个文件是锁着的；它的修改时间就是上次打开的时间。
const IN_USE: &str = "in-use";
/// 抄到一半的，和正在删的，名字以它结尾。
const UNFINISHED: &str = ".tmp";
/// 开始抄之后，最迟这么久也锁上了。
const LOCKED_BY: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub struct Snapshot {
    pub repo: GitRepo,
    pub commit: Commit,
    pub changes: Vec<CommittedChange>,
    /// 仓库根目录的那份拷贝。[`Snapshot::copy`] 完成之后才有。
    pub root: PathBuf,
    /// 用户原来的工作区。
    pub workspace: PathBuf,
    /// 原来的工作区对应到拷贝里的哪个文件夹；那时还没有它，就是整个仓库。
    pub copied_workspace: PathBuf,
    /// 正在下载和写文件的命令，不看了就叫停。
    pub job: Job,
    /// 看改动要用的内容已经齐了。正在下载的人拿着锁，别人等他下完。
    pub(super) has_changes: Mutex<bool>,
    /// 拷贝，和说明它有没有人用的文件，都在这个文件夹里。
    entry: PathBuf,
}

/// 抄到哪一步了。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyStep {
    /// 下载了百分之几；还没开始传时不知道。
    Downloading(Option<u8>),
    Writing,
}

impl Snapshot {
    /// `name` 是哈希、分支、标签或者 `HEAD~2` 这样的写法。只问清楚是哪次提交、改了哪些文件，
    /// 不用等全部代码；拷贝以后放在 `store` 里。不行的话返回给用户看的原因。
    pub fn open(workspace: &Path, name: &str, store: &Path) -> Result<Self, String> {
        let repo =
            GitRepo::containing(workspace).ok_or("This folder is not in a git repository")?;
        let commit = repo
            .commit(name)
            .ok_or_else(|| format!("No such commit: {name}"))?;
        let unreadable = |error: &dyn std::fmt::Display| {
            let short = &commit.short;
            format!("Could not read commit {short}: {error}")
        };
        let changes = repo
            .changes_in(&commit)
            .ok_or_else(|| unreadable(&"git failed"))?;
        // 语言服务器会把符号链接换成真正的路径，这里先换好，才认得出是同一个文件。
        let store = fs::create_dir_all(store).and_then(|()| store.canonicalize());
        let store = store.map_err(|error| unreadable(&error))?;
        let folder = repo.root.file_name().unwrap_or("repository".as_ref());
        let mut entry = OsString::from(&commit.hash);
        entry.push("-");
        entry.push(folder);
        let entry = store.join(entry);
        let root = entry.join(folder);

        let real = workspace.canonicalize();
        let real = real.as_deref().unwrap_or(workspace);
        let inside = real.strip_prefix(&repo.root).unwrap_or(Path::new(""));
        let has_folder = !inside.as_os_str().is_empty() && repo.has_folder(&commit.hash, inside);
        Ok(Self {
            copied_workspace: match has_folder {
                true => root.join(inside),
                false => root.clone(),
            },
            workspace: workspace.to_path_buf(),
            repo,
            commit,
            changes,
            root,
            job: Job::default(),
            has_changes: Mutex::new(false),
            entry,
        })
    }

    /// 文件 `path` 在这次提交之前的内容；这次没改过它，或者它是新的就没有。
    pub fn text_before(&self, path: &Path) -> Option<String> {
        let path = path.strip_prefix(&self.root).ok()?;
        let change = self.changes.iter().find(|change| change.path == path)?;
        self.repo.text_of(change.before.as_ref()?)
    }

    /// 文件 `path` 在这次提交之后的内容，不用等拷贝。那时没有它，或者不是文本时没有。
    pub fn text_after(&self, path: &Path) -> Option<String> {
        let path = path.strip_prefix(&self.root).ok()?;
        self.repo.text_in(&self.commit.hash, path)
    }

    /// 看改动要用的内容，缺的先一次下完。
    pub fn download_changes(&self) -> Result<(), String> {
        let has_changes = self.has_changes.lock();
        let mut has_changes = has_changes.unwrap_or_else(PoisonError::into_inner);
        if *has_changes {
            return Ok(());
        }
        let trees = [Some(&self.commit.hash), self.commit.base.as_ref()];
        let trees: Vec<&str> = trees.into_iter().flatten().map(String::as_str).collect();
        let paths = self.changes.iter();
        let paths = paths.flat_map(|change| change.old_path.iter().chain([&change.path]));
        let paths: Vec<&Path> = paths.map(PathBuf::as_path).collect();
        // 一个路径都不给，意思是全都要。
        if !paths.is_empty() {
            let downloaded = self.repo.download(&self.job, &trees, &paths, |_| {});
            downloaded.map_err(|error| format!("Could not download the changes: {error}"))?;
        }
        *has_changes = true;
        Ok(())
    }

    /// 把全部代码抄出来，以前抄好的直接用。返回的文件是一把锁，拿着它，别的 nekode 清理时
    /// 就不会删掉这一份。
    pub fn copy(&self, mut hear: impl FnMut(CopyStep)) -> Result<Option<File>, String> {
        loop {
            if self.root.is_dir() {
                let in_use = hold(&self.entry);
                // 刚好被别的 nekode 当作旧的删掉了，就再抄一次。
                if self.root.is_dir() {
                    return Ok(in_use);
                }
            }
            // 用户先看的是改动，别和它抢着下载。
            self.download_changes()?;
            match self.write_copy(&mut hear) {
                Ok(in_use) => return Ok(in_use),
                // 别的 nekode 抢先抄好了，用它的。
                Err(_) if self.root.is_dir() => {}
                Err(error) => {
                    let short = &self.commit.short;
                    return Err(format!("Could not copy the code of {short}: {error}"));
                }
            }
        }
    }

    /// 先写在旁边再改名，中途被打断也不会留下半份。
    fn write_copy(&self, hear: &mut impl FnMut(CopyStep)) -> io::Result<Option<File>> {
        let unfinished = beside(&self.entry);
        fs::create_dir_all(&unfinished)?;
        // 锁跟着文件走，改了名也还锁着。
        let in_use = hold(&unfinished);
        let written = self
            .check_out(&unfinished, hear)
            .and_then(|()| fs::rename(&unfinished, &self.entry));
        if let Err(error) = written {
            let _ = fs::remove_dir_all(&unfinished);
            return Err(error);
        }
        Ok(in_use)
    }

    /// 用一份临时的暂存区把提交里的文件写到 `to` 里，仓库自己的暂存区不动。
    fn check_out(&self, to: &Path, hear: &mut impl FnMut(CopyStep)) -> io::Result<()> {
        let hash = self.commit.hash.as_str();
        let downloading = |percent| hear(CopyStep::Downloading(percent));
        self.repo.download(&self.job, &[hash], &[], downloading)?;
        hear(CopyStep::Writing);
        let root = to.join(self.root.file_name().unwrap_or_default());
        fs::create_dir(&root)?;
        let index = to.join("index");
        let command = || {
            let mut command = git_command(&self.repo.root);
            command
                // 要全部的文件；暂存区也不要拆出一部分放进仓库里。
                .args(["-c", "core.sparseCheckout=false"])
                .args(["-c", "core.splitIndex=false"])
                .env("GIT_INDEX_FILE", &index)
                // 大文件只留下说明，不去网上下载。
                .env("GIT_LFS_SKIP_SMUDGE", "1");
            command
        };
        let run = |command: &mut Command| self.job.run(command, &[], |_| {});
        run(command().args(["read-tree", hash]))?;
        let mut prefix = OsString::from("--prefix=");
        prefix.push(&root);
        prefix.push("/");
        run(command()
            .args(["checkout-index", "--all", "--force"])
            .arg(prefix))?;
        fs::remove_file(index)
    }

    /// 删掉旧的拷贝。可能要一会儿，不要在主线程上做。
    pub fn remove_old(&self) {
        let Some(store) = self.entry.parent() else {
            return;
        };
        if let Err(error) = remove_unused(store, MAX_KEPT, MAX_AGE) {
            tracing::warn!(%error, store = %store.display(), "cannot remove old snapshots");
        }
    }
}

/// 说明正在用这一份。有的文件系统不能加锁，那就算了。
fn hold(entry: &Path) -> Option<File> {
    let file = File::create(entry.join(IN_USE)).ok()?;
    let _ = file.set_modified(SystemTime::now());
    file.lock_shared().ok()?;
    Some(file)
}

/// 同一个地方的临时名字，每次都不一样。
fn beside(entry: &Path) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut name = entry.as_os_str().to_os_string();
    name.push(format!(".{}-{count}{UNFINISHED}", std::process::id()));
    PathBuf::from(name)
}

/// 除了最近用过的 `keep` 份，和还有人用着的，都删掉。`max_age` 之前用的也删，
/// 上次抄到一半就断了的也删。
fn remove_unused(store: &Path, keep: usize, max_age: Duration) -> io::Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(store)? {
        let path = entry?.path();
        let used = fs::metadata(path.join(IN_USE)).or_else(|_| fs::metadata(&path));
        let used = used.and_then(|meta| meta.modified());
        entries.push((used.unwrap_or(SystemTime::UNIX_EPOCH), path));
    }
    entries.sort_unstable_by(|a, b| b.cmp(a));
    let mut kept = 0;
    for (used, path) in entries {
        let is_unfinished = path.to_string_lossy().ends_with(UNFINISHED);
        let is_older_than = |limit| used.elapsed().is_ok_and(|age| age > limit);
        let is_wanted = match is_unfinished {
            // 刚开始抄的，可能还没来得及锁上。
            true => !is_older_than(LOCKED_BY),
            false => kept < keep && !is_older_than(max_age),
        };
        if is_wanted || is_held(&path) {
            kept += usize::from(!is_unfinished);
            continue;
        }
        // 先改名，删到一半时别的 nekode 不会拿去用。
        let doomed = match is_unfinished {
            true => path,
            false => {
                let doomed = beside(&path);
                fs::rename(&path, &doomed)?;
                doomed
            }
        };
        fs::remove_dir_all(doomed)?;
    }
    Ok(())
}

fn is_held(entry: &Path) -> bool {
    let file = File::open(entry.join(IN_USE));
    file.is_ok_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)))
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/git/snapshot.rs"]
mod tests;
