use crate::core::text_input;
use crate::kernel::{Action, Effect, InputDialogKind, OverlayKind};

use super::DispatchResult;

/// 不能提交时，说明原因。
fn validation_error(kind: &InputDialogKind, value: &str) -> Option<&'static str> {
    match kind {
        InputDialogKind::LspWorkspaceSymbols => value.is_empty().then_some("Query required"),
        _ if value.is_empty() => Some("Name required"),
        InputDialogKind::LspRename { .. } => value
            .contains(char::is_whitespace)
            .then_some("Name cannot contain spaces"),
        InputDialogKind::NewFile { .. }
        | InputDialogKind::NewFolder { .. }
        | InputDialogKind::ExplorerRename { .. } => {
            (value.contains(['/', '\\']) || matches!(value, "." | "..")).then_some("Invalid name")
        }
    }
}

impl super::Store {
    pub(super) fn reduce_input_dialog_action(&mut self, action: Action) -> DispatchResult {
        let dialog = &mut self.state.ui.input_dialog;
        if !dialog.visible {
            return DispatchResult::changed(false);
        }
        match action {
            Action::InputDialogAppend(ch) => {
                dialog.error = None;
                text_input::insert(
                    &mut dialog.value,
                    &mut dialog.cursor,
                    ch.encode_utf8(&mut [0; 4]),
                );
                DispatchResult::changed(true)
            }
            Action::InputDialogBackspace => {
                let changed = text_input::backspace(&mut dialog.value, &mut dialog.cursor);
                if changed {
                    dialog.error = None;
                }
                DispatchResult::changed(changed)
            }
            Action::InputDialogCursorLeft => {
                DispatchResult::changed(text_input::move_left(&dialog.value, &mut dialog.cursor))
            }
            Action::InputDialogCursorRight => {
                DispatchResult::changed(text_input::move_right(&dialog.value, &mut dialog.cursor))
            }
            Action::InputDialogAccept => self.submit_input_dialog(),
            Action::InputDialogCancel => {
                dialog.reset();
                DispatchResult::changed(true)
            }
            _ => unreachable!("non-input-dialog action passed to reduce_input_dialog_action"),
        }
    }

    fn submit_input_dialog(&mut self) -> DispatchResult {
        let dialog = &mut self.state.ui.input_dialog;
        let value = dialog.value.trim();
        let error = dialog
            .kind
            .as_ref()
            .and_then(|kind| validation_error(kind, value));
        if let Some(error) = error {
            let previous = dialog.error.replace(error.to_string());
            return DispatchResult::changed(previous.as_deref() != Some(error));
        }

        let value = value.to_string();
        let kind = dialog.kind.take();
        dialog.reset();

        let effect = match kind {
            None => None,
            Some(InputDialogKind::NewFile { parent_dir }) => {
                Some(Effect::CreateFile(parent_dir.join(value)))
            }
            Some(InputDialogKind::NewFolder { parent_dir }) => {
                Some(Effect::CreateDir(parent_dir.join(value)))
            }
            Some(InputDialogKind::ExplorerRename { from }) => {
                let to = from.with_file_name(value);
                let allowed = to != from
                    && self.state.is_workspace_entry(&from)
                    && self.state.is_workspace_entry(&to);
                allowed.then_some(Effect::RenamePath {
                    from,
                    to,
                    overwrite: false,
                })
            }
            Some(InputDialogKind::LspRename { path, position }) => Some(Effect::LspRenameRequest {
                path,
                position,
                new_name: value,
            }),
            Some(InputDialogKind::LspWorkspaceSymbols) => {
                self.state.symbols.clear();
                self.state.symbols_are_global = true;
                self.open_overlay(OverlayKind::Symbols);
                let servers = self.state.lsp.server_capabilities.iter();
                let unable = servers.filter(|(_, can)| !can.workspace_symbols);
                Some(Effect::LspWorkspaceSymbolsRequest {
                    query: value,
                    unable: unable.map(|(key, _)| key.clone()).collect(),
                })
            }
        };
        DispatchResult {
            effects: Vec::from_iter(effect),
            state_changed: true,
        }
    }
}
