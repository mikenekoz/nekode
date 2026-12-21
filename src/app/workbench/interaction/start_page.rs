use super::super::render::MAX_RECENT;
use super::super::state::StartAction;
use super::super::{util, Workbench};
use crate::core::event::{MouseButton, MouseEvent, MouseEventKind};
use crate::kernel::services::adapters::KeybindingContext;
use crate::kernel::Action as KernelAction;
use crate::tui::view::EventResult;

impl Workbench {
    pub(in super::super) fn handle_start_page_mouse(&mut self, event: &MouseEvent) -> EventResult {
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return EventResult::Ignored;
        }
        let action = self
            .frame_layout
            .start_page
            .iter()
            .find(|(area, _)| util::rect_contains(*area, event.column, event.row))
            .map(|(_, action)| action.clone());
        let action = match action {
            Some(StartAction::OpenFile(path)) => KernelAction::OpenPath(path),
            Some(StartAction::Run(command)) => KernelAction::RunCommand(command),
            None => return EventResult::Ignored,
        };
        let _ = self.dispatch_kernel(action);
        EventResult::Consumed
    }

    /// 启动页上按数字键打开第 `index` 个最近文件。
    pub(super) fn open_recent_file(&mut self, index: usize) -> bool {
        if self.active_editor_tab().is_some()
            || !matches!(
                self.keybinding_context(),
                KeybindingContext::Editor | KeybindingContext::SidebarExplorer
            )
        {
            return false;
        }
        let file = self.recent_files.existing().take(MAX_RECENT).nth(index);
        let Some(path) = file.map(|file| self.recent_files.absolute(file)) else {
            return false;
        };
        let _ = self.dispatch_kernel(KernelAction::OpenPath(path));
        true
    }
}
