//! 每个工作区最近打开过的文件，存在缓存目录里，供启动页列出。

use super::workspace_file;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub(super) const FILE_NAME: &str = "recent_files.json";
const MAX_FILES: usize = 20;

#[derive(Default, Serialize, Deserialize)]
struct Record {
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
        let record: Option<Record> = storage
            .as_deref()
            .map(|storage| workspace_file::load(storage, &root));
        let files = record.unwrap_or_default().files;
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
        if let Some(storage) = self.storage.as_deref() {
            let files = self.files.clone();
            workspace_file::save(storage, &self.root, Record { files });
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/adapters/recent_files.rs"]
mod tests;
