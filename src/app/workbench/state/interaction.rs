//! 鼠标交互的临时状态：正在拖什么、停在哪里。

use super::super::interaction::MinimapDrag;
use super::super::mouse_tracker::EditorMouseTracker;

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct InteractionState {
    pub(in crate::app::workbench) sidebar_split_dragging: bool,
    /// 正在拖编辑区的滚动条：指针抓在滑块的第几行。
    pub(in crate::app::workbench) editor_scrollbar_drag: Option<u16>,
    pub(in crate::app::workbench) editor_scrollbar_hover: bool,
    pub(in crate::app::workbench) minimap_drag: Option<MinimapDrag>,
    /// 指针在第几个标签上。
    pub(in crate::app::workbench) hovered_tab: Option<usize>,
    pub(in crate::app::workbench) editor_mouse: EditorMouseTracker,
}
