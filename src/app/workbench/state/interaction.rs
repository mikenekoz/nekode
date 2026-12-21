//! 交互临时状态：分割线拖拽、滚动条拖拽/悬停、编辑区的点击与拖选。
//! 这些都是由输入事件驱动的瞬时状态，与业务状态分开。

use super::super::mouse_tracker::EditorMouseTracker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::workbench) struct EditorScrollbarDragState {
    pub(in crate::app::workbench) pane: usize,
    pub(in crate::app::workbench) grab_offset: u16,
}

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct InteractionState {
    pub(in crate::app::workbench) sidebar_split_dragging: bool,
    pub(in crate::app::workbench) editor_scrollbar_drag: Option<EditorScrollbarDragState>,
    pub(in crate::app::workbench) editor_scrollbar_hover: Option<usize>,
    pub(in crate::app::workbench) editor_mouse: EditorMouseTracker,
}
