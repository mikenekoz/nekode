//! 小地图的图块：在后台线程生成，生成好之前先显示旧的。

use crate::core::wakeup::WakeupSender;
use crate::kernel::editor::TabId;
use crate::views::{MinimapTile, TileSource};
use rustc_hash::FxHashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;

/// 停止输入这么久才重画，连续打字时不必每个字都生成一遍。
const SETTLE_TIME: Duration = Duration::from_millis(150);
/// 最多留多少块，超过就丢掉最久没显示的。
const MAX_TILES: usize = 40;

type TileKey = (TabId, usize);

pub(in crate::app::workbench) struct MinimapState {
    tiles: FxHashMap<TileKey, Tile>,
    finished: Receiver<FinishedTile>,
    finished_tx: Sender<FinishedTile>,
    executor: Handle,
    wakeup: Option<WakeupSender>,
    /// 上次看到的标签页与编辑版本，以及它是什么时候变的。
    edited: Option<(TabId, u64, Instant)>,
    /// 还有块在等停止输入。
    is_waiting: bool,
    clock: u64,
}

#[derive(Default)]
struct Tile {
    content: Option<MinimapTile>,
    /// 生成时用的内容的指纹；和现在的不同就该重新生成。
    stamp: u64,
    is_rendering: bool,
    last_shown: u64,
}

struct FinishedTile {
    key: TileKey,
    stamp: u64,
    content: MinimapTile,
}

impl MinimapState {
    pub(in crate::app::workbench) fn new(executor: Handle, wakeup: Option<WakeupSender>) -> Self {
        let (finished_tx, finished) = channel();
        Self {
            tiles: FxHashMap::default(),
            finished,
            finished_tx,
            executor,
            wakeup,
            edited: None,
            is_waiting: false,
            clock: 0,
        }
    }

    /// 每帧开始时调用，记下正文有没有变。
    pub(in crate::app::workbench) fn begin_frame(&mut self, tab: TabId, edit_version: u64) {
        self.clock += 1;
        self.is_waiting = false;
        let is_same = matches!(self.edited, Some((t, v, _)) if (t, v) == (tab, edit_version));
        if !is_same {
            self.edited = Some((tab, edit_version, Instant::now()));
        }
    }

    /// 取出要显示的块。内容过时就在后台重新生成，这期间返回旧的。
    pub(in crate::app::workbench) fn tile(
        &mut self,
        key: TileKey,
        stamp: u64,
        cell_pixels: Option<(u16, u16)>,
        source: impl FnOnce() -> TileSource,
    ) -> Option<&MinimapTile> {
        let is_settled = self
            .edited
            .is_none_or(|(_, _, at)| at.elapsed() >= SETTLE_TIME);
        let tile = self.tiles.entry(key).or_default();
        tile.last_shown = self.clock;
        let is_stale = tile.content.is_none() || tile.stamp != stamp;
        if is_stale && !tile.is_rendering {
            if is_settled || tile.content.is_none() {
                tile.is_rendering = true;
                let source = source();
                let finished = self.finished_tx.clone();
                let wakeup = self.wakeup.clone();
                self.executor.spawn_blocking(move || {
                    let content = MinimapTile::render(&source, key.1, cell_pixels);
                    let _ = finished.send(FinishedTile {
                        key,
                        stamp,
                        content,
                    });
                    if let Some(wakeup) = wakeup {
                        wakeup.wake();
                    }
                });
            } else {
                self.is_waiting = true;
            }
        }
        self.tiles.get(&key)?.content.as_ref()
    }

    /// 收下生成好的块。返回要不要重画。
    pub(in crate::app::workbench) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(finished) = self.finished.try_recv() {
            let Some(tile) = self.tiles.get_mut(&finished.key) else {
                continue;
            };
            tile.is_rendering = false;
            tile.stamp = finished.stamp;
            // 画出来一样就留着旧的，不用再传一遍给终端。
            let old = tile.content.as_ref();
            if !old.is_some_and(|old| old.looks_like(&finished.content)) {
                tile.content = Some(finished.content);
            }
            // 生成期间内容可能又变了，再画一次才会发现。
            changed = true;
        }
        self.drop_unused();

        let settled_at = self.edited.map(|(_, _, at)| at + SETTLE_TIME);
        if self.is_waiting && settled_at.is_some_and(|at| at <= Instant::now()) {
            self.is_waiting = false;
            changed = true;
        }
        changed
    }

    fn drop_unused(&mut self) {
        if self.tiles.len() > MAX_TILES {
            let mut shown: Vec<u64> = self.tiles.values().map(|tile| tile.last_shown).collect();
            shown.sort_unstable();
            let oldest_kept = shown[shown.len() - MAX_TILES / 2];
            self.tiles.retain(|_, tile| tile.last_shown >= oldest_kept);
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/minimap.rs"]
mod tests;
