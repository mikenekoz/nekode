//! 每个工作区上次关掉时开着的标签页，存在缓存目录里。

use super::workspace_file;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "sessions.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSession {
    pub tabs: Vec<SavedTab>,
    /// 当时正看着哪个文件。
    pub active: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTab {
    pub path: PathBuf,
    /// 光标在第几行、第几个字。
    pub cursor: (usize, usize),
    /// 屏幕最上面是第几行。
    pub top: usize,
}

impl SavedSession {
    pub fn default_storage() -> Option<PathBuf> {
        super::settings::app_cache_dir().map(|dir| dir.join(FILE_NAME))
    }

    pub fn load(storage: &Path, root: &Path) -> Self {
        workspace_file::load(storage, root)
    }

    pub fn save(self, storage: &Path, root: &Path) {
        workspace_file::save(storage, root, self);
    }
}
