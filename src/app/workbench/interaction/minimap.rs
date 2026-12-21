use super::super::Workbench;
use crate::ui::core::geom::Pos;

/// 正在拖小地图的视口框：从哪一行格子、正文滚动到哪里时开始的。
#[derive(Debug, Clone, Copy)]
pub(in super::super) struct MinimapDrag {
    start_row: u16,
    start_offset: usize,
}

impl Workbench {
    /// 点视口框是抓住它，点别处先跳过去。
    pub(super) fn press_minimap(&mut self, x: u16, y: u16) -> bool {
        let Some(view) = self.frame_layout.minimap else {
            return false;
        };
        if !view.area.contains(Pos::new(x, y)) {
            return false;
        }
        let row = y - view.area.y;
        if !view.is_on_slider(row) {
            let height = self
                .active_editor_tab()
                .map_or(0, |tab| tab.viewport.height);
            self.scroll_editor_to(view.line_at(row).saturating_sub(height / 2));
        }
        let start_offset = self.active_editor_tab().map(|tab| tab.viewport.line_offset);
        self.interaction.minimap_drag = start_offset.map(|start_offset| MinimapDrag {
            start_row: y,
            start_offset,
        });
        true
    }

    pub(super) fn drag_minimap(&mut self, y: u16) -> bool {
        let (Some(drag), Some(view)) = (self.interaction.minimap_drag, self.frame_layout.minimap)
        else {
            return false;
        };
        let lines = view.lines_for_drag(isize::from(y as i16) - isize::from(drag.start_row as i16));
        self.scroll_editor_to(drag.start_offset.saturating_add_signed(lines));
        true
    }
}
