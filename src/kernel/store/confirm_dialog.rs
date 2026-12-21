use crate::kernel::state::ConfirmDialogState;
use crate::kernel::{Action, EditorAction, Effect, PendingAction};

use super::DispatchResult;

impl super::Store {
    pub(super) fn open_confirm_dialog(
        &mut self,
        message: String,
        on_confirm: PendingAction,
    ) -> DispatchResult {
        self.state.ui.confirm_dialog = ConfirmDialogState {
            visible: true,
            message,
            on_confirm: Some(on_confirm),
        };
        DispatchResult::changed(true)
    }

    pub(super) fn reduce_confirm_dialog_action(&mut self, action: Action) -> DispatchResult {
        if let Action::ShowConfirmDialog {
            message,
            on_confirm,
        } = action
        {
            return self.open_confirm_dialog(message, on_confirm);
        }
        if !self.state.ui.confirm_dialog.visible {
            return DispatchResult::changed(false);
        }

        let dialog = std::mem::take(&mut self.state.ui.confirm_dialog);
        let mut result = match action {
            Action::ConfirmDialogAccept => match dialog.on_confirm {
                Some(pending) => self.run_pending(pending),
                None => DispatchResult::changed(true),
            },
            Action::ConfirmDialogCancel => DispatchResult::changed(true),
            _ => unreachable!("non-confirm-dialog action passed to reduce_confirm_dialog_action"),
        };
        result.state_changed = true;
        result
    }

    fn run_pending(&mut self, pending: PendingAction) -> DispatchResult {
        let effect = match pending {
            PendingAction::CloseTab { pane, index } => {
                return self.dispatch(Action::Editor(EditorAction::CloseTabAt { pane, index }));
            }
            PendingAction::CloseTabsBatch { pane, tab_ids } => {
                return self.dispatch(Action::Editor(EditorAction::CloseTabsById {
                    pane,
                    tab_ids,
                }));
            }
            PendingAction::DeletePath { path, is_dir } => self
                .state
                .is_workspace_entry(&path)
                .then_some(Effect::DeletePath { path, is_dir }),
            PendingAction::RenamePath {
                from,
                to,
                overwrite,
            } => (self.state.is_workspace_entry(&from) && self.state.is_workspace_entry(&to))
                .then_some(Effect::RenamePath {
                    from,
                    to,
                    overwrite,
                }),
            PendingAction::CopyPath {
                from,
                to,
                overwrite,
            } => (self.state.is_workspace_entry(&from) && self.state.is_workspace_entry(&to))
                .then_some(Effect::CopyPath {
                    from,
                    to,
                    overwrite,
                }),
        };
        effect.into()
    }
}
