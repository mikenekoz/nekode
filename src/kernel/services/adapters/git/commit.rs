//! 历史上的某次提交：它的说明，和它改了哪些文件。

use super::{git, text, GitRepo};
use crate::kernel::services::ports::{Commit, FileChange};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const EXECUTABLE: &str = "100755";
const SUBMODULE: &str = "160000";

/// 仓库里存着的一份文件内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    mode: String,
    id: String,
}

impl Blob {
    /// 那时没有这个文件的话，权限全是 0。
    fn new(mode: &str, id: &str) -> Option<Self> {
        let exists = mode.bytes().any(|digit| digit != b'0');
        exists.then(|| Self {
            mode: mode.to_string(),
            id: id.to_string(),
        })
    }

    pub fn is_executable(&self) -> bool {
        self.mode == EXECUTABLE
    }
}

/// 一次提交里改过的一个文件。路径都相对仓库的根目录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedChange {
    pub path: PathBuf,
    /// 改名之前叫什么；没改名就没有。
    pub old_path: Option<PathBuf>,
    pub change: FileChange,
    /// 这次提交之前的内容；新文件没有。
    pub before: Option<Blob>,
    /// 这次提交之后的内容；删掉的没有。
    pub after: Option<Blob>,
}

impl GitRepo {
    /// `name` 是哈希、分支、标签或者 `HEAD~2` 这样的写法；没有这样一次提交时没有。
    pub fn commit(&self, name: &str) -> Option<Commit> {
        // `--` 开头的也当成名字，不是选项。
        let object = format!("{name}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &object,
        ];
        let hash = String::from_utf8(git(&self.root, args)?).ok()?;
        let args = [
            "log",
            "-1",
            "--no-show-signature",
            "--encoding=UTF-8",
            "--date=format-local:%Y-%m-%d %H:%M",
            "--format=%H%x00%h%x00%P%x00%an%x00%ad%x00%ar%x00%s%x00%b",
            hash.trim(),
        ];
        parse_commit(&String::from_utf8_lossy(&git(&self.root, args)?))
    }

    /// 这次提交改了哪些文件，按路径排序。合并提交只和第一个父提交比。
    pub fn changes_in(&self, commit: &Commit) -> Option<Vec<CommittedChange>> {
        let mut args = vec!["diff-tree", "-r", "-z", "-M", "--raw", "--no-commit-id"];
        match &commit.base {
            Some(base) => args.extend([base.as_str(), &commit.hash]),
            None => args.extend(["--root", &commit.hash]),
        }
        let mut changes = parse_changes(&git(&self.root, args)?);
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        Some(changes)
    }

    /// 那次提交里有没有文件夹 `path`，相对仓库的根目录。
    pub(super) fn has_folder(&self, hash: &str, path: &Path) -> bool {
        let object = object_in(hash, path);
        let kind = git(&self.root, ["cat-file".as_ref(), "-t".as_ref(), &*object]);
        kind.is_some_and(|kind| kind.trim_ascii() == b"tree")
    }

    /// 那次提交里的文件 `path`；没有它，或者不是文本时没有。
    pub(super) fn text_in(&self, hash: &str, path: &Path) -> Option<String> {
        let object = object_in(hash, path);
        let args = ["cat-file".as_ref(), "blob".as_ref(), &*object];
        text(git(&self.root, args)?)
    }

    /// 不是文本，或者太大时没有。
    pub fn text_of(&self, blob: &Blob) -> Option<String> {
        // 子模块只记着它在哪次提交，和 git 一样写成一行字。
        if blob.mode == SUBMODULE {
            return Some(format!("Subproject commit {}\n", blob.id));
        }
        text(git(&self.root, ["cat-file", "blob", &blob.id])?)
    }
}

/// `hash:path`，git 用它指某次提交里的文件或文件夹。
fn object_in(hash: &str, path: &Path) -> OsString {
    let mut object = OsString::from(format!("{hash}:"));
    object.push(path);
    object
}

fn parse_commit(output: &str) -> Option<Commit> {
    let mut fields = output.splitn(8, '\0');
    let mut next = || fields.next().map(str::to_string);
    let (hash, short, parents) = (next()?, next()?, next()?);
    let mut parents = parents.split_whitespace();
    let base = parents.next().map(str::to_string);
    Some(Commit {
        hash,
        short,
        base,
        is_merge: parents.next().is_some(),
        author: next()?,
        date: next()?,
        age: next()?,
        subject: next()?,
        body: next()?.trim().to_string(),
    })
}

/// `git diff-tree --raw -z` 的输出：`:旧权限 新权限 旧内容 新内容 种类`，接着是路径，
/// 改名的有两条路径，先旧后新。各段以 0 结尾。
fn parse_changes(output: &[u8]) -> Vec<CommittedChange> {
    let mut fields = output.split(|byte| *byte == 0);
    let mut changes = Vec::new();
    while let Some(info) = fields.next() {
        let info = String::from_utf8_lossy(info);
        let info: Vec<&str> = info.trim_start_matches(':').split(' ').collect();
        let [old_mode, new_mode, old_id, new_id, kind] = info[..] else {
            continue;
        };
        // 文件名不一定是 UTF-8。
        let mut path = || {
            fields
                .next()
                .map(|path| PathBuf::from(OsStr::from_bytes(path)))
        };
        let Some(first) = path() else {
            break;
        };
        let renamed = kind.starts_with('R').then(&mut path).flatten();
        let (path, old_path) = match renamed {
            Some(new) => (new, Some(first)),
            None => (first, None),
        };
        let before = Blob::new(old_mode, old_id);
        let after = Blob::new(new_mode, new_id);
        let change = match (&before, &after) {
            _ if old_path.is_some() => FileChange::Renamed,
            (None, _) => FileChange::Added,
            (_, None) => FileChange::Deleted,
            _ => FileChange::Modified,
        };
        changes.push(CommittedChange {
            path,
            old_path,
            change,
            before,
            after,
        });
    }
    changes
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/git/commit.rs"]
mod tests;
