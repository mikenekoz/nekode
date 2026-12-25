//! 把某次提交的全部代码抄一份到缓存目录里，好像那时的工作区一样打开着看。
//!
//! 语言服务器只认磁盘上的文件，所以要真的写出来。用户自己的工作区、暂存区和分支都不动。

use super::{git_command, CommittedChange, GitRepo};
use crate::kernel::services::ports::Commit;
use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

/// 只留最近看过的这么多份，再旧的删掉：里面除了代码，还有语言服务器编译出来的东西，可能很大。
const MAX_KEPT: usize = 5;
/// 这么久没看过的也删掉。
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// 正在看的那份，这个文件是锁着的；它的修改时间就是上次打开的时间。
const IN_USE: &str = "in-use";
/// 抄到一半的，和正在删的，名字以它结尾。
const UNFINISHED: &str = ".tmp";

#[derive(Debug)]
pub struct Snapshot {
    pub repo: GitRepo,
    pub commit: Commit,
    pub changes: Vec<CommittedChange>,
    /// 仓库根目录的那份拷贝。
    pub root: PathBuf,
    /// 用户原来的工作区。
    pub workspace: PathBuf,
    /// 原来的工作区对应到拷贝里的哪个文件夹；那时还没有它，就是整个仓库。
    pub copied_workspace: PathBuf,
    /// 拿着它，别的 nekode 清理时就不会删掉这一份。
    _in_use: Option<File>,
}

impl Snapshot {
    /// `name` 是哈希、分支、标签或者 `HEAD~2` 这样的写法，拷贝放在 `store` 里。
    /// 不行的话返回给用户看的原因。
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
        let (root, in_use) =
            copy_of(&repo, &commit.hash, store).map_err(|error| unreadable(&error))?;

        let real = workspace.canonicalize();
        let real = real.as_deref().unwrap_or(workspace);
        let copied = real
            .strip_prefix(&repo.root)
            .map(|inside| root.join(inside));
        // 接上空路径会多出一个斜杠。
        let copied: Option<PathBuf> = copied.ok().map(|copied| copied.components().collect());
        Ok(Self {
            copied_workspace: copied
                .filter(|copied| copied.is_dir())
                .unwrap_or_else(|| root.clone()),
            workspace: workspace.to_path_buf(),
            repo,
            commit,
            changes,
            root,
            _in_use: in_use,
        })
    }

    /// 拷贝里的文件 `path` 在这次提交之前的内容；这次没改过它，或者它是新的就没有。
    pub fn text_before(&self, path: &Path) -> Option<String> {
        let path = path.strip_prefix(&self.root).ok()?;
        let change = self.changes.iter().find(|change| change.path == path)?;
        self.repo.text_of(change.before.as_ref()?)
    }

    /// 删掉旧的拷贝。可能要一会儿，所以自己开一个线程，退出时也不用等它。
    pub fn remove_old(store: PathBuf) {
        std::thread::spawn(move || {
            if let Err(error) = remove_unused(&store, MAX_KEPT, MAX_AGE) {
                tracing::warn!(%error, store = %store.display(), "cannot remove old snapshots");
            }
        });
    }
}

/// 找到以前抄好的，没有就现在抄。返回仓库根目录的拷贝，和表示正在用它的锁。
fn copy_of(repo: &GitRepo, hash: &str, store: &Path) -> io::Result<(PathBuf, Option<File>)> {
    fs::create_dir_all(store)?;
    // 语言服务器会把符号链接换成真正的路径，这里先换好，才认得出是同一个文件。
    let store = store.canonicalize()?;
    let name = repo.root.file_name().unwrap_or("repository".as_ref());
    let mut entry = OsString::from(hash);
    entry.push("-");
    entry.push(name);
    let entry = store.join(entry);
    let root = entry.join(name);
    loop {
        if !root.is_dir() {
            write_copy(repo, hash, &entry, name.as_ref())?;
        }
        let in_use = hold(&entry);
        // 刚好被别的 nekode 当作旧的删掉了，就再抄一次。
        if root.is_dir() {
            return Ok((root, in_use));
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

/// 先写在旁边再改名，中途被打断也不会留下半份。
fn write_copy(repo: &GitRepo, hash: &str, entry: &Path, name: &Path) -> io::Result<()> {
    let unfinished = beside(entry);
    let written =
        check_out(repo, hash, &unfinished, name).and_then(|()| fs::rename(&unfinished, entry));
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&unfinished);
        // 别的 nekode 抢先抄好了，用它的。
        return match entry.join(name).is_dir() {
            true => Ok(()),
            false => Err(error),
        };
    }
    Ok(())
}

/// 同一个地方的临时名字，每次都不一样。
fn beside(entry: &Path) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut name = entry.as_os_str().to_os_string();
    name.push(format!(".{}-{count}{UNFINISHED}", std::process::id()));
    PathBuf::from(name)
}

/// 用一份临时的暂存区把提交里的文件写到 `to/name` 里，仓库自己的暂存区不动。
fn check_out(repo: &GitRepo, hash: &str, to: &Path, name: &Path) -> io::Result<()> {
    let root = to.join(name);
    fs::create_dir_all(&root)?;
    let index = to.join("index");
    let command = || {
        let mut command = git_command(&repo.root);
        command
            // 要全部的文件；暂存区也不要拆出一部分放进仓库里。
            .args(["-c", "core.sparseCheckout=false"])
            .args(["-c", "core.splitIndex=false"])
            .env("GIT_INDEX_FILE", &index)
            // 大文件只留下说明，不去网上下载。
            .env("GIT_LFS_SKIP_SMUDGE", "1");
        command
    };
    run(command().args(["read-tree", hash]))?;
    let mut prefix = OsString::from("--prefix=");
    prefix.push(&root);
    prefix.push("/");
    run(command()
        .args(["checkout-index", "--all", "--force"])
        .arg(prefix))?;
    fs::remove_file(index)
}

fn run(command: &mut Command) -> io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.lines().next().unwrap_or("git failed");
    Err(io::Error::other(said.to_string()))
}

/// 除了最近用过的 `keep` 份，和还有人用着的，都删掉。`max_age` 之前用的也删。
fn remove_unused(store: &Path, keep: usize, max_age: Duration) -> io::Result<()> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(store)? {
        let path = entry?.path();
        let is_unfinished = path.to_string_lossy().ends_with(UNFINISHED);
        let used = match is_unfinished {
            true => fs::metadata(&path),
            false => fs::metadata(path.join(IN_USE)),
        };
        let used = used.and_then(|meta| meta.modified());
        let used = used.unwrap_or(SystemTime::UNIX_EPOCH);
        entries.push((used, is_unfinished, path));
    }
    entries.sort_unstable_by(|a, b| b.cmp(a));
    let mut kept = 0;
    for (used, is_unfinished, path) in entries {
        let is_old = used.elapsed().is_ok_and(|age| age > max_age);
        // 没抄完的可能是别的 nekode 正在抄，很久了才说明是上次断在那里的。
        let is_wanted = !is_old && (is_unfinished || kept < keep);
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
