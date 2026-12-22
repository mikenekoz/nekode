//! 浮层列表共用的选择与滚动。
//!
//! 诊断、引用、符号、代码操作、搜索结果都是一列可以上下选、可以滚动、可以点的行，
//! 差别只在条目类型。按键、滚轮和绘制通过 [`ListPanel`] 操作，不必分辨是哪一种。

use std::ops::Range;

/// 与条目类型无关的列表操作。返回 `bool` 的都表示“有没有变化”。
pub trait ListPanel {
    fn row_count(&self) -> usize;
    fn selected_index(&self) -> usize;
    fn scroll_offset(&self) -> usize;
    fn set_view_height(&mut self, height: usize) -> bool;
    /// 移动一行；到头后绕回另一端。
    fn move_selection(&mut self, delta: isize) -> bool;
    fn scroll(&mut self, delta: isize) -> bool;
    fn click_row(&mut self, row: usize) -> bool;
}

#[derive(Debug)]
pub struct ListSelectionState<T> {
    items: Vec<T>,
    selected_index: usize,
    view_height: usize,
    scroll_offset: usize,
}

// derive 会要求 `T: Default`，条目类型没有。
impl<T> Default for ListSelectionState<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            selected_index: 0,
            view_height: 0,
            scroll_offset: 0,
        }
    }
}

impl<T> ListPanel for ListSelectionState<T> {
    fn row_count(&self) -> usize {
        self.items.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    fn set_view_height(&mut self, height: usize) -> bool {
        let height = height.max(1);
        if self.view_height == height {
            return false;
        }
        self.view_height = height;
        self.clamp_scroll();
        true
    }

    fn move_selection(&mut self, delta: isize) -> bool {
        let Some(last) = self.items.len().checked_sub(1) else {
            return false;
        };
        let row = match delta {
            0 => return false,
            d if d < 0 => self.selected_index.checked_sub(1).unwrap_or(last),
            _ if self.selected_index < last => self.selected_index + 1,
            _ => 0,
        };
        self.select(row)
    }

    fn scroll(&mut self, delta: isize) -> bool {
        let before = self.scroll_offset;
        self.scroll_offset = before.saturating_add_signed(delta);
        self.clamp_scroll();
        self.scroll_offset != before
    }

    fn click_row(&mut self, row: usize) -> bool {
        row < self.items.len() && self.select(row)
    }
}

impl<T> ListSelectionState<T> {
    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn selected(&self) -> Option<&T> {
        self.items.get(self.selected_index)
    }

    pub fn clear(&mut self) -> bool {
        if self.items.is_empty() {
            return false;
        }
        self.items.clear();
        self.selected_index = 0;
        self.scroll_offset = 0;
        true
    }

    /// 选中一行并滚到看得见它。
    pub(in crate::kernel) fn select(&mut self, row: usize) -> bool {
        let row = row.min(self.items.len().saturating_sub(1));
        let changed = self.selected_index != row;
        self.selected_index = row;
        self.scroll_offset = self
            .scroll_offset
            .clamp((row + 1).saturating_sub(self.view_height.max(1)), row);
        self.clamp_scroll();
        changed
    }

    /// 把 `range` 里的条目换成 `items`。选中的在它后面时跟着移动，仍然选着同一条；
    /// 没有往下选过的，留在第一行。
    pub(in crate::kernel) fn splice(&mut self, range: Range<usize>, items: Vec<T>) {
        let selected = self.selected_index;
        let row = match selected > 0 && selected >= range.end {
            true => selected - range.len() + items.len(),
            false => selected,
        };
        self.items.splice(range, items);
        self.select(row);
    }

    /// 增删条目，并把选中行与滚动位置收回合法范围。
    pub(in crate::kernel) fn edit_items<R>(&mut self, edit: impl FnOnce(&mut Vec<T>) -> R) -> R {
        let result = edit(&mut self.items);
        self.select(self.selected_index);
        result
    }

    fn clamp_scroll(&mut self) {
        let max = self.items.len().saturating_sub(self.view_height.max(1));
        self.scroll_offset = self.scroll_offset.min(max);
    }
}

impl<T: PartialEq> ListSelectionState<T> {
    pub fn set_items(&mut self, items: Vec<T>) -> bool {
        if self.items == items {
            return false;
        }
        self.edit_items(|old| *old = items);
        true
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/list_selection.rs"]
mod tests;
