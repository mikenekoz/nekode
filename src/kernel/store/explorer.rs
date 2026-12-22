use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::state::renamed_path;
use crate::kernel::{Action, EditorAction, Effect};
use std::path::PathBuf;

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
                let (state_changed, effects) = self.state.explorer.apply_dir_loaded(path, entries);
                DispatchResult {
                    effects,
                    state_changed,
                }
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
                let mut state_changed = self.state.explorer.rename_in_clipboard(&from, &to);
                state_changed |= self
                    .state
                    .explorer
                    .apply_path_renamed(from.clone(), to.clone());
                self.state.notes.rename(&from, &to);
                self.state.jumps.rename(&from, &to);
                let renamed = |tab: &EditorTabState| renamed_path(tab.path.as_deref()?, &from, &to);
                let mut effects = Vec::new();
                for pane in 0..self.state.editor.panes.len() {
                    let tabs = &self.state.editor.panes[pane].tabs;
                    let taken: Vec<PathBuf> = tabs.iter().filter_map(renamed).collect();
                    // 原来的文件被盖掉了，它的标签页也没用了；没保存过的留着。
                    let is_replaced = |tab: &&EditorTabState| {
                        let path = tab.path.as_ref();
                        !tab.dirty
                            && renamed(tab).is_none()
                            && path.is_some_and(|path| taken.contains(path))
                    };
                    let replaced = tabs.iter().filter(is_replaced).map(|tab| tab.id);
                    let tab_ids: Vec<TabId> = replaced.collect();
                    if !tab_ids.is_empty() {
                        let close = EditorAction::CloseTabs { pane, tab_ids };
                        effects.extend(self.state.editor.dispatch_action(close).1);
                    }
                }

                let mut open_paths_changed = false;
                for pane in &mut self.state.editor.panes {
                    for tab in &mut pane.tabs {
                        if let Some(path) = renamed(tab) {
                            tab.set_path(path);
                            open_paths_changed = true;
                        }
                    }
                }

                if open_paths_changed {
                    self.state.editor.open_paths_version =
                        self.state.editor.open_paths_version.saturating_add(1);
                    state_changed = true;
                }

                DispatchResult {
                    effects,
                    state_changed,
                }
            }
            _ => unreachable!("non-explorer action passed to reduce_explorer_action"),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/explorer.rs"]
mod tests;
