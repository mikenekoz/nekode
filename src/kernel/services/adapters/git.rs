//! 向 git 打听哪些文件改过、改之前是什么样。只读，不碰暂存区，也不提交。

mod commit;
mod download;
mod snapshot;

pub use commit::{Blob, CommittedChange};
pub use download::Job;
pub use snapshot::{CopyStep, Snapshot};

use crate::kernel::services::ports::FileChange;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// 比这还大的文件不比较。
const MAX_LEN: usize = 8 * 1024 * 1024;
/// 和 git 一样，开头这么多字节里有 0 就当成二进制。
const BINARY_SNIFF_LEN: usize = 8000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRepo {
    pub root: PathBuf,
    git_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: PathBuf,
    pub change: FileChange,
    /// 上次提交里它叫什么；新文件没有。
    pub old_path: Option<PathBuf>,
    /// 上次提交里它能不能执行。
    pub was_executable: bool,
    /// 现在或者上次提交里是符号链接。
    pub is_link: bool,
}

/// 两次取到的不一样，就说明上次提交换了（提交、切换分支、重置）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeadStamp([Option<SystemTime>; 2]);

impl GitRepo {
    /// `dir` 所在的仓库；不在仓库里或者没装 git 时没有。
    pub fn containing(dir: &Path) -> Option<Self> {
        let args = ["rev-parse", "--show-toplevel", "--absolute-git-dir"];
        let output = git(dir, args)?;
        let output = String::from_utf8(output).ok()?;
        let mut lines = output.lines().map(PathBuf::from);
        Some(Self {
            root: lines.next()?,
            git_dir: lines.next()?,
        })
    }

    pub fn head_stamp(&self) -> HeadStamp {
        let modified = |name: &str| {
            let meta = std::fs::metadata(self.git_dir.join(name));
            meta.and_then(|meta| meta.modified()).ok()
        };
        HeadStamp([modified("HEAD"), modified("logs/HEAD")])
    }

    /// 上次提交里 `path` 的内容；那时没有这个文件，或者不是文本时没有。
    pub fn committed_text(&self, path: &Path) -> Option<String> {
        // git 给出的 `root` 不含符号链接，`path` 可能含。
        let real = path.canonicalize();
        let real = real.as_deref().unwrap_or(path);
        let relative = real.strip_prefix(&self.root).ok()?;
        let mut object = std::ffi::OsString::from("HEAD:");
        object.push(relative);
        let args = [OsStr::new("cat-file"), OsStr::new("blob"), &object];
        text(git(&self.root, args)?)
    }

    /// 所有还没提交的改动，按路径排序。
    pub fn changed_files(&self) -> Vec<ChangedFile> {
        let args = [
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ];
        let output = git(&self.root, args).unwrap_or_default();
        let output = String::from_utf8_lossy(&output);
        let mut files = parse_status(&self.root, &output);
        files.sort_by(|a, b| a.path.cmp(&b.path));
        // 从暂存区里删掉、磁盘上还留着的会列两次，前一条才知道上次提交里有它。
        files.dedup_by(|later, earlier| later.path == earlier.path);
        files
    }
}

/// 磁盘上的文件现在的内容；太大或者不是文本时没有。
pub fn text_on_disk(path: &Path) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    (len <= MAX_LEN as u64).then(|| std::fs::read(path).ok().and_then(text))?
}

fn text(bytes: Vec<u8>) -> Option<String> {
    let sniffed = &bytes[..bytes.len().min(BINARY_SNIFF_LEN)];
    let is_text = bytes.len() <= MAX_LEN && !sniffed.contains(&0);
    is_text.then(|| String::from_utf8(bytes).ok())?
}

/// 准备在 `dir` 里运行一条不改动仓库的 git 命令。
fn git_command(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command
        // 仓库里的设置可以让 git 运行任意程序来监视文件，不用它。
        .args(["-c", "core.fsmonitor=false"])
        .current_dir(dir)
        // 不为了刷新缓存去写仓库，免得挡住用户自己运行的 git。
        .env("GIT_OPTIONAL_LOCKS", "0")
        // 部分克隆的仓库可能要联网。需要密码就算失败，不能到终端上来问。
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .stdin(Stdio::null());
    command
}

/// 在 `dir` 里运行一条只读的 git 命令，失败时没有输出。
fn git<A: AsRef<OsStr>>(dir: &Path, args: impl IntoIterator<Item = A>) -> Option<Vec<u8>> {
    match git_command(dir).args(args).output() {
        Ok(output) if output.status.success() => Some(output.stdout),
        Ok(_) => None,
        Err(error) => {
            tracing::debug!(%error, "cannot run git");
            None
        }
    }
}

/// `git status --porcelain=v2 -z` 的输出：每条以 0 结尾，改名的后面再跟一条旧路径。
fn parse_status(root: &Path, output: &str) -> Vec<ChangedFile> {
    let mut entries = output.split('\0');
    let mut files = Vec::new();
    while let Some(entry) = entries.next() {
        let Some((kind, rest)) = entry.split_once(' ') else {
            continue;
        };
        // 路径里可能有空格，前面的字段数是固定的。
        let field_count = match kind {
            "1" => 7,
            "2" => 8,
            "u" => 9,
            "?" => 0,
            _ => continue,
        };
        let Some(path) = rest.splitn(field_count + 1, ' ').last() else {
            continue;
        };
        let path = root.join(path);
        // 它在上次提交里的权限，符号链接也写在这里；那时没有它就全是 0。
        let old_mode = match kind {
            "1" | "2" => rest.split(' ').nth(2),
            // 合并时的冲突，我们这边的在第四个字段。
            "u" => rest.split(' ').nth(3),
            _ => None,
        };
        let meta = path.symlink_metadata();
        let old_path = match kind {
            "2" => entries.next().map(|old| root.join(old)),
            _ => old_mode
                .filter(|mode| *mode != "000000")
                .map(|_| path.clone()),
        };
        let change = match (&old_path, meta.is_ok()) {
            // 新增之后又删掉，等于没动过。
            (None, false) => continue,
            (None, true) => FileChange::Added,
            (Some(_), false) => FileChange::Deleted,
            (Some(old), true) if *old != path => FileChange::Renamed,
            (Some(_), true) => FileChange::Modified,
        };
        files.push(ChangedFile {
            path,
            change,
            old_path,
            was_executable: old_mode == Some("100755"),
            is_link: old_mode == Some("120000") || meta.is_ok_and(|meta| meta.is_symlink()),
        });
    }
    files
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/adapters/git.rs"]
mod tests;
