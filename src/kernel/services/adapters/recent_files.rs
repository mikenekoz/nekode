//! 每个工作区最近打开过的文件，存在缓存目录里，供启动页列出。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(super) const FILE_NAME: &str = "recent_files.json";
const MAX_FILES: usize = 20;
const MAX_WORKSPACES: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct WorkspaceEntry {
    root: PathBuf,
    /// 相对工作区根目录，最近的在前。
    files: Vec<PathBuf>,
}

pub struct RecentFiles {
    root: PathBuf,
    files: Vec<PathBuf>,
    /// 为 `None` 时只留在内存里。
    storage: Option<PathBuf>,
}

impl RecentFiles {
    pub fn load(root: PathBuf, storage: Option<PathBuf>) -> Self {
        let files = storage
            .as_deref()
            .map(read_entries)
            .unwrap_or_default()
            .into_iter()
            .find(|entry| entry.root == root)
            .map(|entry| entry.files)
            .unwrap_or_default();
        Self {
            root,
            files,
            storage,
        }
    }

    pub fn default_storage() -> Option<PathBuf> {
        super::settings::app_cache_dir().map(|dir| dir.join(FILE_NAME))
    }

    /// 仍然存在的文件，最近的在前。
    pub fn existing(&self) -> impl Iterator<Item = &Path> {
        self.files
            .iter()
            .filter(|file| self.root.join(file).is_file())
            .map(PathBuf::as_path)
    }

    pub fn absolute(&self, file: &Path) -> PathBuf {
        self.root.join(file)
    }

    /// 把 `path` 记为最近打开；工作区之外的文件不记。
    pub fn record(&mut self, path: &Path) {
        let Ok(file) = path.strip_prefix(&self.root) else {
            return;
        };
        if self.files.first().is_some_and(|first| first == file) {
            return;
        }
        let file = file.to_path_buf();
        self.files.retain(|other| *other != file);
        self.files.insert(0, file);
        self.files.truncate(MAX_FILES);
        self.save();
    }

    fn save(&self) {
        let Some(storage) = self.storage.as_deref() else {
            return;
        };
        // 每次都重新读：别的 nekode 进程可能刚写过其他工作区的记录。
        let mut entries = read_entries(storage);
        entries.retain(|entry| entry.root != self.root);
        entries.insert(
            0,
            WorkspaceEntry {
                root: self.root.clone(),
                files: self.files.clone(),
            },
        );
        entries.truncate(MAX_WORKSPACES);
        if let Err(err) = write_entries(storage, &entries) {
            tracing::warn!(error = %err, "save recent files failed");
        }
    }
}

fn read_entries(storage: &Path) -> Vec<WorkspaceEntry> {
    std::fs::read(storage)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

fn write_entries(storage: &Path, entries: &[WorkspaceEntry]) -> std::io::Result<()> {
    if let Some(parent) = storage.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // 先写临时文件再改名，中途被打断也不会留下半个 JSON。
    let temp = storage.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&temp, serde_json::to_vec(entries)?)?;
    std::fs::rename(&temp, storage)
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/adapters/recent_files.rs"]
mod tests;
