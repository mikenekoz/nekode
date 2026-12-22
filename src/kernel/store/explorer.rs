use crate::kernel::{Action, Effect};

use super::DispatchResult;

impl super::Store {
    pub(super) fn reduce_explorer_action(&mut self, action: Action) -> DispatchResult {
        match action {
            Action::ExplorerSetViewHeight { height } => {
                DispatchResult::changed(self.state.explorer.set_view_height(height))
            }
            Action::ExplorerScroll { delta } => {
                DispatchResult::changed(self.state.explorer.scroll(delta))
            }
            Action::ExplorerClickRow { row, now } => {
                let (state_changed, effects) = self.state.explorer.click_row(row, now);
                DispatchResult {
                    effects,
                    state_changed,
                }
            }
            Action::ExplorerMovePath { from, to } => {
                if self.state.ui.input_dialog.visible
                    || self.state.ui.confirm_dialog.is_some()
                    || from == to
                    || !self.state.is_workspace_entry(&from)
                    || !self.state.is_workspace_entry(&to)
                {
                    return DispatchResult::changed(false);
                }

                DispatchResult {
                    effects: vec![Effect::RenamePath {
                        from,
                        to,
                        overwrite: false,
                    }],
                    state_changed: false,
                }
            }
            Action::DirLoaded { path, entries } => {
                DispatchResult::changed(self.state.explorer.apply_dir_loaded(path, entries))
            }
            Action::DirLoadError { path } => {
                DispatchResult::changed(self.state.explorer.apply_dir_load_error(path))
            }
            Action::ExplorerPathCreated { path, is_dir } => {
                DispatchResult::changed(self.state.explorer.apply_path_created(path, is_dir))
            }
            Action::ExplorerPathDeleted { path } => DispatchResult::changed({
                let clipboard_changed = self
                    .state
                    .explorer
                    .clear_clipboard_if_deleted_path(path.as_path());
                let changed = self.state.explorer.apply_path_deleted(path);
                changed || clipboard_changed
            }),
            Action::ExplorerPathRenamed { from, to } => {
                let mut state_changed = self
                    .state
                    .explorer
                    .clear_clipboard_if_cut_source_renamed(from.as_path());
                state_changed |= self
                    .state
                    .explorer
                    .apply_path_renamed(from.clone(), to.clone());
                self.state.notes.rename(&from, &to);
                let mut open_paths_changed = false;

                for pane in &mut self.state.editor.panes {
                    for tab in &mut pane.tabs {
                        let path = tab.path.as_deref();
                        let Some(rest) = path.and_then(|path| path.strip_prefix(&from).ok()) else {
                            continue;
                        };
                        // `join("")` 会多出一个结尾的斜杠。
                        let renamed = if rest.as_os_str().is_empty() {
                            to.clone()
                        } else {
                            to.join(rest)
                        };
                        tab.set_path(renamed);
                        open_paths_changed = true;
                    }
                }

                if open_paths_changed {
                    self.state.editor.open_paths_version =
                        self.state.editor.open_paths_version.saturating_add(1);
                    state_changed = true;
                }

                DispatchResult::changed(state_changed)
            }
            _ => unreachable!("non-explorer action passed to reduce_explorer_action"),
        }
    }
}
