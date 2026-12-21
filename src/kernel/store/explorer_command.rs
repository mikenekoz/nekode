use crate::core::event::KeyCode;
use crate::core::Command;
use crate::kernel::state::ExplorerClipboardMode;
use crate::kernel::{FocusTarget, InputDialogKind, PendingAction};

use super::DispatchResult;

/// 滚轮或翻页键一次滚动几行。
const SCROLL_ROWS: isize = 3;

impl super::Store {
    pub(super) fn reduce_explorer_command(&mut self, command: Command) -> DispatchResult {
        match command {
            Command::ExplorerNewFile => {
                let parent_dir = self.state.explorer.selected_create_parent_dir();
                self.open_input_dialog(
                    "New File",
                    String::new(),
                    InputDialogKind::NewFile { parent_dir },
                )
            }
            Command::ExplorerNewFolder => {
                let parent_dir = self.state.explorer.selected_create_parent_dir();
                self.open_input_dialog(
                    "New Folder",
                    String::new(),
                    InputDialogKind::NewFolder { parent_dir },
                )
            }
            Command::ExplorerRename => self.open_rename_dialog(),
            Command::ExplorerDelete => self.confirm_delete_selected(),
            Command::ExplorerCut => DispatchResult::changed(
                self.set_explorer_clipboard_from_selection(ExplorerClipboardMode::Cut),
            ),
            Command::ExplorerCopy => DispatchResult::changed(
                self.set_explorer_clipboard_from_selection(ExplorerClipboardMode::Copy),
            ),
            Command::ExplorerPaste => self.explorer_paste_effect().into(),
            // 其余是在文件树里移动，焦点不在上面时不该动它。
            _ if self.state.ui.focus != FocusTarget::Explorer => DispatchResult::changed(false),
            Command::ExplorerActivate => self.state.explorer.activate_selected().into(),
            Command::ExplorerUp => DispatchResult::changed(self.state.explorer.move_selection(-1)),
            Command::ExplorerDown => DispatchResult::changed(self.state.explorer.move_selection(1)),
            Command::ExplorerCollapse => {
                DispatchResult::changed(self.state.explorer.collapse_selected())
            }
            Command::ExplorerScrollUp => {
                DispatchResult::changed(self.state.explorer.scroll(-SCROLL_ROWS))
            }
            Command::ExplorerScrollDown => {
                DispatchResult::changed(self.state.explorer.scroll(SCROLL_ROWS))
            }
            _ => unreachable!("non-explorer command passed to reduce_explorer_command"),
        }
    }

    fn open_rename_dialog(&mut self) -> DispatchResult {
        let Some((path, _)) = self.state.explorer.selected_path_and_kind() else {
            return DispatchResult::changed(false);
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        match name {
            Some(name) if self.state.is_workspace_entry(&path) => self.open_input_dialog(
                "Rename",
                name,
                InputDialogKind::ExplorerRename { from: path },
            ),
            _ => DispatchResult::changed(false),
        }
    }

    fn confirm_delete_selected(&mut self) -> DispatchResult {
        let Some((path, is_dir)) = self.state.explorer.selected_path_and_kind() else {
            return DispatchResult::changed(false);
        };
        if self.state.ui.confirm_dialog.is_some() || !self.state.is_workspace_entry(&path) {
            return DispatchResult::changed(false);
        }

        let label = self.state.relative_label(&path);
        let message = if is_dir {
            format!("Delete folder \"{label}\" and all contents?")
        } else {
            format!("Delete file \"{label}\"?")
        };
        let delete = PendingAction::DeletePath { path, is_dir };
        self.open_confirm_dialog(message, [(KeyCode::Enter, "Delete", delete)])
    }
}
