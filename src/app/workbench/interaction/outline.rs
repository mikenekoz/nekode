use super::super::util::rect_contains;
use super::super::Workbench;
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::core::Command;
use crate::kernel::{Action as KernelAction, EditorAction};
use crate::tui::view::EventResult;

const SCROLL_STEP: isize = 3;

impl Workbench {
    pub(in super::super) fn handle_outline_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let Some(area) = self.frame_layout.outline_list_area else {
            return EventResult::Ignored;
        };
        let height = area.h as usize;
        let changed = match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.jump_to_outline_item(self.outline.scroll() + (event.row - area.y) as usize)
            }
            MouseEventKind::ScrollUp => self.outline.scroll_by(-SCROLL_STEP, height),
            MouseEventKind::ScrollDown => self.outline.scroll_by(SCROLL_STEP, height),
            _ => false,
        };
        if changed {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    pub(in super::super) fn handle_breadcrumb_mouse(&mut self, event: &MouseEvent) -> EventResult {
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return EventResult::Ignored;
        }
        match self.breadcrumb_at(event.column, event.row) {
            Some(item) if self.jump_to_outline_item(item) => EventResult::Consumed,
            _ => EventResult::Ignored,
        }
    }

    pub(in super::super) fn breadcrumb_at(&self, x: u16, y: u16) -> Option<usize> {
        self.frame_layout
            .breadcrumbs
            .iter()
            .find(|(area, _)| rect_contains(*area, x, y))
            .map(|&(_, item)| item)
    }

    fn jump_to_outline_item(&mut self, index: usize) -> bool {
        let Some(line) = self.outline.items().get(index).map(|item| item.line) else {
            return false;
        };
        let Some(rope) = self.active_editor_tab().map(|tab| tab.buffer.rope()) else {
            return false;
        };
        // 大纲可能比正文旧一拍，行号按当前内容收紧。
        let line = line.min(rope.len_lines().saturating_sub(1));
        let indent: usize = rope
            .line(line)
            .chars()
            .take_while(|ch| matches!(ch, ' ' | '\t'))
            .count();
        let byte_offset = rope.line_to_byte(line) + indent;
        let pane = self.active_editor_pane();
        let _ = self.dispatch_kernel(KernelAction::RunCommand(Command::FocusEditor));
        let _ = self.dispatch_kernel(KernelAction::Editor(EditorAction::GotoByteOffset {
            pane,
            byte_offset,
        }));
        true
    }
}
