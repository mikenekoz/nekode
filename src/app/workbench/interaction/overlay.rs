use super::super::util;
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::core::Command;
use crate::kernel::{Action as KernelAction, OverlayKind, SearchResultItem};

impl Workbench {
    /// 居中浮层鼠标：点击框外即关闭；点击结果行选中并打开；滚轮滚动列表。
    /// 浮层是 telescope 风格，主交互走键盘，这里只做最直接的点选。
    pub(in super::super) fn handle_overlay_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let Some(kind) = self.store.state().ui.overlay.active else {
            return EventResult::Ignored;
        };
        let Some(popup) = self.frame_layout.overlay_area else {
            return EventResult::Ignored;
        };

        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if !util::rect_contains(popup, event.column, event.row) {
                    let _ = self.dispatch_kernel(KernelAction::RunCommand(Command::CloseOverlay));
                    return EventResult::Consumed;
                }

                let Some(list) = self
                    .frame_layout
                    .overlay_list_area
                    .filter(|list| util::rect_contains(*list, event.column, event.row))
                else {
                    return EventResult::Consumed;
                };
                let visible_row = (event.row - list.y) as usize;

                self.click_overlay_row(kind, visible_row);
                EventResult::Consumed
            }
            MouseEventKind::ScrollUp => {
                let _ =
                    self.dispatch_kernel(KernelAction::RunCommand(Command::SearchResultsScrollUp));
                EventResult::Consumed
            }
            MouseEventKind::ScrollDown => {
                let _ = self
                    .dispatch_kernel(KernelAction::RunCommand(Command::SearchResultsScrollDown));
                EventResult::Consumed
            }
            _ => EventResult::Ignored,
        }
    }

    fn click_overlay_row(&mut self, kind: OverlayKind, visible_row: usize) {
        let state = self.store.state();
        let list = state.overlay_list(kind);
        let row = visible_row + list.scroll_offset();
        if row >= list.row_count() {
            return;
        }

        let is_file_header = kind == OverlayKind::Search
            && matches!(
                state.search.list.items().get(row),
                Some(SearchResultItem::FileHeader { .. })
            );
        let command = if is_file_header {
            Command::SearchResultsToggleExpand
        } else {
            Command::SearchResultsOpenSelected
        };
        let _ = self.dispatch_kernel(KernelAction::ListClickRow { kind, row });
        let _ = self.dispatch_kernel(KernelAction::RunCommand(command));
    }
}
