//! 悬浮窗与补全文档的显示状态。纯展示，不含业务决策。

use crate::kernel::services::ports::LspPosition;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::layout::Insets;
use crate::views::hover::HoverTextCache;
use crate::views::markdown::MarkdownTextCache;
use std::path::PathBuf;
use std::time::Instant;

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
    pub(in crate::app::workbench) shown: Option<ShownHover>,
    /// 鼠标在窗口里的哪里，停在能点的字上时加下划线。
    pub(in crate::app::workbench) mouse: Option<(u16, u16)>,
    /// 鼠标是在窗口里按下的，松开也归窗口管。
    pub(in crate::app::workbench) is_pressed: bool,
    /// 鼠标离开了单词，还没到窗口里。
    pub(in crate::app::workbench) leaving: Option<LeavingHover>,
}

#[derive(Debug, Clone, Copy)]
pub(in crate::app::workbench) struct LeavingHover {
    /// 离窗口最近的时候有多远。
    pub(in crate::app::workbench) distance: u16,
    /// 到这时还没进去就关掉。
    pub(in crate::app::workbench) until: Instant,
}

impl HoverPopupRenderState {
    /// 没有显示：不接滚轮和点击，下一次从头开始。
    pub(in crate::app::workbench) fn hide(&mut self) {
        self.viewport.hide();
        self.viewport.scroll_to_top();
        self.shown = None;
        self.mouse = None;
        self.is_pressed = false;
        self.leaving = None;
    }
}

/// 上一帧把悬浮窗画成了什么样。
#[derive(Debug, Clone, Copy)]
pub(in crate::app::workbench) struct ShownHover {
    /// 是哪一次悬停，点进去看别的类型也还算这一次。
    pub(in crate::app::workbench) root: i32,
    /// 正在看第几次问到的、第几层。
    pub(in crate::app::workbench) level: (i32, usize),
    /// 定义到了才知道窗口会变多长，在那之前可以换边、变小。
    pub(in crate::app::workbench) is_settled: bool,
    pub(in crate::app::workbench) is_below: bool,
    pub(in crate::app::workbench) size: (u16, u16),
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

    /// `(x, y)` 离窗口多远，没显示时没有。一格的高大约是宽的两倍。
    pub(in crate::app::workbench) fn distance(&self, (x, y): (u16, u16)) -> Option<u16> {
        let area = self.area?;
        let away = |at: u16, start: u16, end: u16| {
            start.saturating_sub(at).max((at + 1).saturating_sub(end))
        };
        let columns = away(x, area.x, area.right());
        let rows = away(y, area.y, area.bottom());
        Some(columns.max(rows.saturating_mul(2)))
    }

    /// 屏幕上的 `(x, y)` 是第几行第几列的文字。
    pub(in crate::app::workbench) fn text_at(&self, x: u16, y: u16) -> Option<(usize, u32)> {
        let inner = self.area?.inset(Insets::all(1));
        let is_inside = inner.contains(Pos::new(x, y));
        is_inside.then(|| (self.offset + usize::from(y - inner.y), (x - inner.x).into()))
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
