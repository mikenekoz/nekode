//! 把算起来慢的结果存成文件，按哈希取用。

use super::workspace_file::write_whole;
use std::fs::{self, File};
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

/// 只留最近用过的这么多份。
const MAX_ENTRIES: usize = 16;

#[derive(Debug, Clone)]
pub struct DiskCache {
    dir: PathBuf,
}

impl DiskCache {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// 放在 nekode 自己的缓存目录里，`name` 是文件夹名。
    pub fn named(name: &str) -> Option<Self> {
        super::settings::app_cache_dir().map(|dir| Self::new(dir.join(name)))
    }

    fn path(&self, key: u64) -> PathBuf {
        self.dir.join(format!("{key:016x}"))
    }

    pub fn get(&self, key: u64) -> Option<Vec<u8>> {
        let path = self.path(key);
        let data = fs::read(&path).ok()?;
        // 记下刚用过，清理时先删别的。
        let _ = File::open(&path).and_then(|file| file.set_modified(SystemTime::now()));
        Some(data)
    }

    pub fn put(&self, key: u64, data: &[u8]) {
        let saved = write_whole(&self.path(key), data).and_then(|()| self.remove_oldest());
        if let Err(error) = saved {
            tracing::warn!(%error, dir = %self.dir.display(), "cache write failed");
        }
    }

    fn remove_oldest(&self) -> io::Result<()> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            entries.push((entry.metadata()?.modified()?, entry.path()));
        }
        entries.sort_unstable_by(|a, b| b.cmp(a));
        for (_, path) in entries.iter().skip(MAX_ENTRIES) {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/adapters/disk_cache.rs"]
mod tests;
