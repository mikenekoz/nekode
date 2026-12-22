//! 有批注但没打开的文件：隔一会儿看看磁盘上变了没有，好让批注跟着代码走。

use rustc_hash::FxHashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const INTERVAL: Duration = Duration::from_secs(2);

/// 修改时间和大小；没有这个文件时是空的。
type Stamp = Option<(SystemTime, u64)>;

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct NotedFiles {
    /// 上次读的是哪个版本。
    stamps: FxHashMap<PathBuf, Stamp>,
    checked_at: Option<Instant>,
}

impl NotedFiles {
    pub(in crate::app::workbench) fn is_due(&self) -> bool {
        self.checked_at.is_none_or(|at| at.elapsed() >= INTERVAL)
    }

    /// `closed` 是现在没打开的那些，返回其中要重新读的。
    pub(in crate::app::workbench) fn changed(&mut self, closed: Vec<PathBuf>) -> Vec<PathBuf> {
        self.checked_at = Some(Instant::now());
        // 打开过的不记得了：关掉时编辑器里的内容可能和磁盘上的不一样。
        self.stamps.retain(|path, _| closed.contains(path));
        let mut changed = closed;
        changed.retain(|path| {
            let meta = std::fs::metadata(path).ok();
            let stamp = meta.and_then(|meta| Some((meta.modified().ok()?, meta.len())));
            self.stamps.insert(path.clone(), stamp) != Some(stamp)
        });
        changed
    }
}
