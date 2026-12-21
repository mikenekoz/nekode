//! 渲染缓存：各区域画出来的尺寸、按标签页的 markdown 视图。只服务于绘制，不参与业务决策。

use crate::kernel::editor::TabId;
use crate::kernel::OverlayKind;
use crate::views::editor::markdown_cache::MarkdownViewState;
use rustc_hash::FxHashMap;

#[derive(Default)]
pub(in crate::app::workbench) struct RenderCache {
    pub(in crate::app::workbench) editor_size: Measured<(u16, u16)>,
    pub(in crate::app::workbench) explorer_height: Measured<u16>,
    pub(in crate::app::workbench) overlay_height: Measured<(OverlayKind, u16)>,
    pub(in crate::app::workbench) markdown_views: FxHashMap<TabId, MarkdownViewState>,
}

/// 绘制时才知道的尺寸。画完一帧再告诉内核，且只在变化时告诉一次。
#[derive(Debug)]
pub(in crate::app::workbench) struct Measured<T> {
    drawn: Option<T>,
    reported: Option<T>,
}

impl<T> Default for Measured<T> {
    fn default() -> Self {
        Self {
            drawn: None,
            reported: None,
        }
    }
}

impl<T: Copy + PartialEq> Measured<T> {
    pub(in crate::app::workbench) fn set(&mut self, value: T) {
        self.drawn = Some(value);
    }

    /// 取出还没上报过的新值。
    pub(in crate::app::workbench) fn take_change(&mut self) -> Option<T> {
        if self.drawn == self.reported {
            return None;
        }
        self.reported = self.drawn;
        self.reported
    }
}
