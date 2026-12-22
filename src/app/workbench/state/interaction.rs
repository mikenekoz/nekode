//! 鼠标交互的临时状态：正在拖什么、停在哪里。

use super::super::interaction::MinimapDrag;
use super::super::mouse_tracker::EditorMouseTracker;
use crate::kernel::FocusTarget;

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
    /// 指针在侧栏还是编辑区；都不在时没有。
    pub(in crate::app::workbench) pointer_area: Option<FocusTarget>,
    /// 文件树的焦点是指针移过去带来的，没有点过。
    pub(in crate::app::workbench) tree_is_hovered: bool,
}

impl InteractionState {
    /// 正在编辑区里拖着选字，或者拖滚动条、小地图。
    pub(in crate::app::workbench) fn is_dragging_in_editor(&self) -> bool {
        self.editor_mouse.dragging()
            || self.editor_scrollbar_drag.is_some()
            || self.minimap_drag.is_some()
    }
}
