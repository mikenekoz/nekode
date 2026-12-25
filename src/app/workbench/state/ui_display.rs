//! 悬浮窗与补全文档的显示状态。纯展示，不含业务决策。

use crate::kernel::services::ports::LspPosition;
use crate::ui::core::geom::{Pos, Rect};
use crate::views::hover::HoverTextCache;
use crate::views::markdown::MarkdownTextCache;
use std::path::PathBuf;

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct UiDisplayState {
    pub(in crate::app::workbench) hover_popup: HoverPopupRenderState,
    pub(in crate::app::workbench) completion_doc: CompletionDocState,
}

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct HoverPopupRenderState {
    /// 上次问的是哪里：文件、位置、当时的内容版本。
    pub(in crate::app::workbench) last_request: Option<(PathBuf, LspPosition, u64)>,
    pub(in crate::app::workbench) last_anchor: Option<(u16, u16)>,
    pub(in crate::app::workbench) target: Option<IdleHoverTarget>,
    pub(in crate::app::workbench) viewport: PopupViewport,
    pub(in crate::app::workbench) text: HoverTextCache,
    /// 正显示着哪一次悬停、定义到了没有，以及窗口是不是在光标下面。
    /// 用在哪里最后才到，窗口变长了也不换边。
    pub(in crate::app::workbench) shown: Option<((i32, bool), bool)>,
}

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct CompletionDocState {
    pub(in crate::app::workbench) viewport: PopupViewport,
    pub(in crate::app::workbench) text: MarkdownTextCache,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::app::workbench) struct IdleHoverTarget {
    pub(in crate::app::workbench) row: usize,
    pub(in crate::app::workbench) col: usize,
    pub(in crate::app::workbench) anchor: (u16, u16),
}

/// 可滚动浮窗的位置与滚动进度。没显示时不能滚动。
#[derive(Debug, Default)]
pub(in crate::app::workbench) struct PopupViewport {
    area: Option<Rect>,
    /// 能看到的行数，不含边框。
    height: usize,
    total: usize,
    offset: usize,
}

impl PopupViewport {
    /// 记下这一帧画在哪里，返回从第几行画起。
    pub(in crate::app::workbench) fn show(
        &mut self,
        area: Rect,
        height: u16,
        total: usize,
    ) -> usize {
        self.area = Some(area);
        self.height = height as usize;
        self.total = total;
        self.offset = self.offset.min(self.max_offset());
        self.offset
    }

    pub(in crate::app::workbench) fn hide(&mut self) {
        self.area = None;
    }

    pub(in crate::app::workbench) fn scroll_to_top(&mut self) {
        self.offset = 0;
    }

    pub(in crate::app::workbench) fn scroll_by(&mut self, lines: isize) {
        if self.area.is_some() {
            self.offset = self
                .offset
                .saturating_add_signed(lines)
                .min(self.max_offset());
        }
    }

    pub(in crate::app::workbench) fn page(&self) -> isize {
        self.height.max(1) as isize
    }

    pub(in crate::app::workbench) fn contains(&self, x: u16, y: u16) -> bool {
        self.area.is_some_and(|area| area.contains(Pos::new(x, y)))
    }

    fn max_offset(&self) -> usize {
        self.total.saturating_sub(self.height)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/ui_display.rs"]
mod tests;
