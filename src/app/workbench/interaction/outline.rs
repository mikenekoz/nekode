use super::super::util::rect_contains;
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::kernel::Action as KernelAction;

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
        self.dispatch_kernel(KernelAction::JumpToLine(line));
        true
    }
}
