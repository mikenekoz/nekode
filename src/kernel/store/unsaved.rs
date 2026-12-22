//! 关标签页、退出、保存的时候，不悄悄丢掉没保存的修改，也不悄悄覆盖别的程序写的内容。

use crate::core::event::KeyCode;
use crate::kernel::editor::{DiskState, EditorTabState, ReloadCause, TabId};
use crate::kernel::state::AfterSave;
use crate::kernel::{Effect, PendingAction};
use std::path::Path;

use super::DispatchResult;

impl super::Store {
    fn tabs(&self) -> impl Iterator<Item = &EditorTabState> {
        self.state.editor.panes.iter().flat_map(|pane| &pane.tabs)
    }

    pub(super) fn unsaved_tabs(&self, among: impl Fn(TabId) -> bool) -> Vec<TabId> {
        let unsaved = self.tabs().filter(|tab| tab.dirty && among(tab.id));
        unsaved.map(|tab| tab.id).collect()
    }

    fn tab_title(&self, id: TabId) -> &str {
        let tab = self.tabs().find(|tab| tab.id == id);
        tab.map_or("", |tab| tab.title.as_str())
    }

    pub(super) fn close_tabs(&mut self, pane: usize, tab_ids: Vec<TabId>) -> DispatchResult {
        let unsaved = self.unsaved_tabs(|id| tab_ids.contains(&id));
        self.ask_to_save(unsaved, PendingAction::CloseTabs { pane, tab_ids })
    }

    /// 退出或重启。
    pub(super) fn leave(&mut self, then: PendingAction) -> DispatchResult {
        self.ask_to_save(self.unsaved_tabs(|_| true), then)
    }

    /// 要丢掉 `unsaved` 才能做 `then`，先问要不要保存。
    fn ask_to_save(&mut self, unsaved: Vec<TabId>, then: PendingAction) -> DispatchResult {
        let message = match unsaved.as_slice() {
            [] => return self.run_pending(then),
            [id] => format!("Save changes to \"{}\"?", self.tab_title(*id)),
            many => format!("Save changes to {} files?", many.len()),
        };
        let save = PendingAction::SaveTabs {
            tab_ids: unsaved,
            overwrite: false,
            then: Some(Box::new(then.clone())),
        };
        let choices = [
            (KeyCode::Enter, "Save", save),
            (KeyCode::Char('d'), "Don't save", then),
        ];
        self.open_confirm_dialog(message, choices)
    }

    pub(super) fn save_tabs(
        &mut self,
        tab_ids: Vec<TabId>,
        overwrite: bool,
        then: Option<Box<PendingAction>>,
    ) -> DispatchResult {
        let conflict = self.tabs().find(|tab| {
            tab_ids.contains(&tab.id) && tab.disk_state == DiskState::ConflictExternalModified
        });
        if let Some(conflict) = conflict.filter(|_| !overwrite) {
            let message = format!("\"{}\" was changed by another program.", conflict.title);
            let reload = PendingAction::ReloadTab(conflict.id);
            let mut choices = Vec::new();
            // 要退出时不给「重新加载」：加载完并不会接着退出。
            if then.is_none() {
                choices.push((KeyCode::Char('r'), "Reload, losing mine", reload));
            }
            let save = PendingAction::SaveTabs {
                tab_ids,
                overwrite: true,
                then,
            };
            choices.insert(0, (KeyCode::Char('o'), "Overwrite", save));
            return self.open_confirm_dialog(message, choices);
        }

        let mut writing = Vec::new();
        let mut effects = Vec::new();
        for (pane, state) in self.state.editor.panes.iter().enumerate() {
            for tab in state.tabs.iter().filter(|tab| tab_ids.contains(&tab.id)) {
                if let Some(path) = tab.path.clone() {
                    writing.push(path.clone());
                    effects.push(Effect::WriteFile {
                        pane,
                        path,
                        rope: tab.buffer.rope().clone(),
                        revision: tab.history.revision(),
                    });
                }
            }
        }
        self.state.ui.after_save = then.map(|then| AfterSave {
            writing,
            tab_ids,
            then: *then,
        });
        (false, effects).into()
    }

    /// 一个文件写完了。该写的都写完后，接着做保存之后的事；有一个没写成就不做了。
    pub(super) fn finish_save(&mut self, path: &Path, success: bool) -> DispatchResult {
        let Some(mut after) = self.state.ui.after_save.take().filter(|_| success) else {
            return DispatchResult::changed(false);
        };
        after.writing.retain(|writing| writing != path);
        if !after.writing.is_empty() {
            self.state.ui.after_save = Some(after);
            return DispatchResult::changed(false);
        }
        // 写盘的时候又改了的，再问一次。
        self.ask_to_save(
            self.unsaved_tabs(|id| after.tab_ids.contains(&id)),
            after.then,
        )
    }

    pub(super) fn reload_active_tab(&mut self) -> DispatchResult {
        let Some(tab) = self.state.active_tab() else {
            return DispatchResult::changed(false);
        };
        let reload = PendingAction::ReloadTab(tab.id);
        if !tab.dirty {
            return self.run_pending(reload);
        }
        let message = format!("Discard your changes to \"{}\"?", tab.title);
        self.open_confirm_dialog(message, [(KeyCode::Enter, "Reload", reload)])
    }

    pub(super) fn reload_tab(&mut self, id: TabId) -> DispatchResult {
        let panes = self.state.editor.panes.iter_mut().enumerate();
        let request = panes
            .flat_map(|(pane, state)| state.tabs.iter_mut().map(move |tab| (pane, tab)))
            .find(|(_, tab)| tab.id == id)
            .and_then(|(pane, tab)| tab.issue_reload_request(pane, ReloadCause::ManualCommand));
        request.map(Effect::ReloadFile).into()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/store/unsaved.rs"]
mod tests;
