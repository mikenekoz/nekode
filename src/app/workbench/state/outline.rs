//! 侧栏大纲：活动文件的声明列表与滚动位置。

use crate::kernel::editor::{
    outline_for_tab, outline_index_at, EditorTabState, OutlineItem, TabId,
};

#[derive(Default)]
pub(in crate::app::workbench) struct OutlineState {
    /// `items` 是哪个标签页、哪个版本的正文和语法树的。
    source: Option<(TabId, u64, u64)>,
    items: Vec<OutlineItem>,
    scroll: usize,
    /// 上次据以滚动的光标所在项；光标换到别的项才重新跟随，不打断用户自己滚动。
    followed: Option<usize>,
}

fn version_of(tab: &EditorTabState) -> (TabId, u64, u64) {
    (tab.id, tab.edit_version, tab.syntax_revision())
}

impl OutlineState {
    pub(in crate::app::workbench) fn items(&self) -> &[OutlineItem] {
        &self.items
    }

    pub(in crate::app::workbench) fn scroll(&self) -> usize {
        self.scroll
    }

    /// 是否已经换了标签页（含关闭最后一个）。
    pub(in crate::app::workbench) fn is_other_tab(&self, tab: Option<&EditorTabState>) -> bool {
        self.source.map(|(id, ..)| id) != tab.map(|tab| tab.id)
    }

    pub(in crate::app::workbench) fn is_stale(&self, tab: Option<&EditorTabState>) -> bool {
        self.source != tab.map(version_of)
    }

    /// 重新提取；返回内容是否有变化。
    pub(in crate::app::workbench) fn refresh(&mut self, tab: Option<&EditorTabState>) -> bool {
        if self.is_other_tab(tab) {
            self.scroll = 0;
            self.followed = None;
        }
        self.source = tab.map(version_of);
        let items = tab.map(outline_for_tab).unwrap_or_default();
        let changed = items != self.items;
        self.items = items;
        changed
    }

    /// 光标所在项变化时滚动到能看见它，返回该项下标。
    pub(in crate::app::workbench) fn follow(
        &mut self,
        cursor_line: usize,
        height: usize,
    ) -> Option<usize> {
        let current = outline_index_at(&self.items, cursor_line);
        if current != self.followed {
            self.followed = current;
            if let Some(index) = current {
                if index < self.scroll {
                    self.scroll = index;
                } else if index >= self.scroll + height {
                    self.scroll = index + 1 - height;
                }
            }
        }
        self.clamp_scroll(height);
        current
    }

    pub(in crate::app::workbench) fn scroll_by(&mut self, delta: isize, height: usize) -> bool {
        let before = self.scroll;
        self.scroll = self.scroll.saturating_add_signed(delta);
        self.clamp_scroll(height);
        self.scroll != before
    }

    fn clamp_scroll(&mut self, height: usize) {
        self.scroll = self.scroll.min(self.items.len().saturating_sub(height));
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/outline.rs"]
mod tests;
