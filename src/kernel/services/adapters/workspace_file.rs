//! 按工作区记东西的 JSON 文件：每个工作区一条，最近用过的在前。

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_WORKSPACES: usize = 50;

#[derive(Serialize, Deserialize)]
struct Entry<T> {
    root: PathBuf,
    #[serde(flatten)]
    value: T,
}

/// 没有记过，或文件读不了时，是默认值。
pub(super) fn load<T: DeserializeOwned + Default>(storage: &Path, root: &Path) -> T {
    let entry = read(storage).into_iter().find(|entry| entry.root == root);
    entry.map(|entry| entry.value).unwrap_or_default()
}

pub(super) fn save<T: Serialize + DeserializeOwned>(storage: &Path, root: &Path, value: T) {
    // 每次都重新读：别的 nekode 进程可能刚写过其他工作区的记录。
    let mut entries: Vec<Entry<T>> = read(storage);
    entries.retain(|entry| entry.root != root);
    let root = root.to_path_buf();
    entries.insert(0, Entry { root, value });
    entries.truncate(MAX_WORKSPACES);
    let written = serde_json::to_vec(&entries)
        .map_err(Into::into)
        .and_then(|data| write_whole(storage, &data));
    if let Err(error) = written {
        tracing::warn!(%error, storage = %storage.display(), "save failed");
    }
}

fn read<T: DeserializeOwned>(storage: &Path) -> Vec<Entry<T>> {
    std::fs::read(storage)
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

/// 先写临时文件再改名，中途被打断也不会留下半个文件。
pub(super) fn write_whole(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temp, data)?;
    std::fs::rename(&temp, path)
}
