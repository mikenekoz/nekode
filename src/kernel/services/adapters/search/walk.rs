//! 遍历工作区里的文件。全局搜索和快速打开看到的是同一批。

use ignore::{DirEntry, WalkBuilder};
use std::path::Path;

/// 不进隐藏目录，不进 `.gitignore` 忽略的目录（不要求是 git 仓库），也不进依赖和构建缓存。
pub(super) fn walk_workspace(root: &Path) -> WalkBuilder {
    let mut walk = WalkBuilder::new(root);
    walk.require_git(false)
        .filter_entry(|entry| entry.depth() == 0 || !is_generated_dir(entry));
    walk
}

fn is_generated_dir(entry: &DirEntry) -> bool {
    let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
    // 构建工具按约定在自己的输出目录里放这个标记，cargo 的 target 就有。
    is_dir && (entry.file_name() == "node_modules" || entry.path().join("CACHEDIR.TAG").exists())
}

/// 工作区里的所有文件，相对 `root`，用 `/` 分隔，按名称排列。
/// `is_cancelled` 一成立就停下，这时给出的不全。
pub fn list_files(root: &Path, is_cancelled: impl Fn() -> bool) -> Vec<String> {
    walk_workspace(root)
        .sort_by_file_name(|a, b| a.cmp(b))
        .build()
        .take_while(|_| !is_cancelled())
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| !kind.is_dir()))
        .filter_map(|entry| {
            let path = entry.path().strip_prefix(root).ok()?.to_string_lossy();
            Some(match std::path::MAIN_SEPARATOR {
                '/' => path.into_owned(),
                separator => path.replace(separator, "/"),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/search/walk.rs"]
mod tests;
