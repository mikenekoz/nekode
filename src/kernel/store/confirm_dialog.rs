use crate::core::event::KeyCode;
use crate::kernel::state::ConfirmDialog;
use crate::kernel::{Action, DialogChoice, EditorAction, Effect, PendingAction};

use super::DispatchResult;

impl super::Store {
    pub(super) fn open_confirm_dialog(
        &mut self,
        message: String,
        choices: impl IntoIterator<Item = (KeyCode, &'static str, PendingAction)>,
    ) -> DispatchResult {
        let choices = choices
            .into_iter()
            .map(|(key, label, action)| DialogChoice { key, label, action })
            .collect();
        self.state.ui.confirm_dialog = Some(ConfirmDialog { message, choices });
        DispatchResult::changed(true)
    }

    /// 关掉确认框，做选中的那件事；`index` 是空的就什么都不做。
    pub(super) fn answer_confirm_dialog(&mut self, index: Option<usize>) -> DispatchResult {
        let Some(mut dialog) = self.state.ui.confirm_dialog.take() else {
            return DispatchResult::changed(false);
        };
        let chosen = index.filter(|index| *index < dialog.choices.len());
        let mut result = match chosen.map(|index| dialog.choices.swap_remove(index).action) {
            Some(action) => self.run_pending(action),
            None => self.stop_substituting(),
        };
        result.state_changed = true;
        result
    }

    pub(super) fn run_pending(&mut self, pending: PendingAction) -> DispatchResult {
        let effect = match pending {
            PendingAction::CloseTabs { pane, tab_ids } => {
                return self.dispatch(Action::Editor(EditorAction::CloseTabs { pane, tab_ids }));
            }
            PendingAction::SaveTabs {
                tab_ids,
                overwrite,
                then,
            } => return self.save_tabs(tab_ids, overwrite, then),
            PendingAction::ReloadTab(id) => return self.reload_tab(id),
            PendingAction::Substitute(answer) => return self.answer_substitute(answer),
            PendingAction::ClearNotes => return self.clear_notes(),
            PendingAction::Quit => {
                self.state.ui.should_quit = true;
                return (true, vec![Effect::LspShutdown]).into();
            }
            PendingAction::Restart => Some(Effect::Restart {
                root: self.state.workspace_root.clone(),
            }),
            PendingAction::DeletePath { path } => self
                .state
                .is_workspace_entry(&path)
                .then_some(Effect::DeletePath { path }),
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
