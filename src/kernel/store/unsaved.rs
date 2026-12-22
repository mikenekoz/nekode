//! 关标签页、退出、保存的时候，不悄悄丢掉没保存的修改，也不悄悄覆盖别的程序写的内容。

use crate::core::event::KeyCode;
use crate::kernel::editor::{DiskState, EditorTabState, ReloadCause, TabId};
use crate::kernel::{EditorAction, Effect, PendingAction};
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
    pub(super) fn ask_to_save(
        &mut self,
        unsaved: Vec<TabId>,
        then: PendingAction,
    ) -> DispatchResult {
        let message = match unsaved.as_slice() {
            [] => return self.run_pending(then),
            [id] => format!("Save changes to \"{}\"?", self.tab_title(*id)),
            many => format!("Save changes to {} files?", many.len()),
        };
        let save = PendingAction::SaveTabs {
            tab_ids: unsaved,
            overwrite: Vec::new(),
            then: Some(Box::new(then.clone())),
        };
        let choices = [
            (KeyCode::Enter, "Save", save),
            (KeyCode::Char('d'), "Don't save", then),
        ];
        self.open_confirm_dialog(message, choices)
    }

    pub(super) fn save_tab(&mut self, tab_id: TabId, overwrite: bool) -> DispatchResult {
        let overwrite = Vec::from_iter(overwrite.then_some(tab_id));
        self.save_tabs(vec![tab_id], overwrite, None)
    }

    /// 保存这些标签页，全部写完后接着做 `then`。被别的程序改过的一个个问，只有答应了的才覆盖。
    pub(super) fn save_tabs(
        &mut self,
        tab_ids: Vec<TabId>,
        mut overwrite: Vec<TabId>,
        then: Option<Box<PendingAction>>,
    ) -> DispatchResult {
        if let Some(conflict) = self.conflict_among(&tab_ids, &overwrite) {
            let message = format!("\"{}\" was changed by another program.", conflict.title);
            let reload = PendingAction::ReloadTab(conflict.id);
            let mut choices = Vec::new();
            // 要退出时不给「重新加载」：加载完并不会接着退出。
            if then.is_none() {
                choices.push((KeyCode::Char('r'), "Reload, losing mine", reload));
            }
            overwrite.push(conflict.id);
            let save = PendingAction::SaveTabs {
                tab_ids,
                overwrite,
                then,
            };
            choices.insert(0, (KeyCode::Char('o'), "Overwrite", save));
            return self.open_confirm_dialog(message, choices);
        }

        let mut result = DispatchResult::changed(false);
        for tab_id in &tab_ids {
            let end = EditorAction::EndWithNewline { tab_id: *tab_id };
            let (changed, effects) = self.state.editor.dispatch_action(end);
            result.state_changed |= changed;
            result.effects.extend(effects);
        }
        result.effects.extend(self.write_tabs(&tab_ids, &overwrite));
        if let Some(then) = then {
            self.state.ui.after_save.then = Some(*then);
        }
        // 没有要写的，直接做下一件事。
        let next = self.finish_writes();
        result.effects.extend(next.effects);
        result.state_changed |= next.state_changed;
        result
    }

    /// 原样存盘，末尾也不补换行。撤回改动时要和原来的内容一字不差。
    pub(super) fn save_as_is(&mut self, tab_id: TabId) -> DispatchResult {
        match self.conflict_among(&[tab_id], &[]) {
            Some(_) => self.save_tab(tab_id, false),
            None => (false, self.write_tabs(&[tab_id], &[])).into(),
        }
    }

    /// 其中有没有哪个被别的程序改过，又没答应覆盖。
    fn conflict_among(&self, tab_ids: &[TabId], overwrite: &[TabId]) -> Option<&EditorTabState> {
        self.tabs().find(|tab| {
            tab.disk_state == DiskState::ConflictExternalModified
                && tab_ids.contains(&tab.id)
                && !overwrite.contains(&tab.id)
        })
    }

    fn write_tabs(&mut self, tab_ids: &[TabId], overwrite: &[TabId]) -> Vec<Effect> {
        let mut effects = Vec::new();
        for (pane, state) in self.state.editor.panes.iter().enumerate() {
            for tab in state.tabs.iter().filter(|tab| tab_ids.contains(&tab.id)) {
                if let Some(path) = tab.path.clone() {
                    self.state.ui.after_save.writing.push(path.clone());
                    effects.push(Effect::WriteFile {
                        pane,
                        path,
                        rope: tab.buffer.rope().clone(),
                        revision: tab.history.revision(),
                        overwrite: overwrite.contains(&tab.id),
                    });
                }
            }
        }
        effects
    }

    /// 一个文件写完了。有一个没写成，就不做保存之后的事了。
    pub(super) fn finish_save(&mut self, path: &Path, success: bool) -> DispatchResult {
        self.finish_write(path);
        if !success {
            self.state.ui.after_save.then = None;
        }
        self.finish_writes()
    }

    /// 写之前才发现别的程序改过，没有写进去。等别的都写完了再问。
    pub(super) fn refuse_save(&mut self, path: &Path) -> DispatchResult {
        self.finish_write(path);
        let conflicts = self.tabs().filter(|tab| {
            tab.disk_state == DiskState::ConflictExternalModified
                && tab.path.as_deref() == Some(path)
        });
        let conflicts: Vec<TabId> = conflicts.map(|tab| tab.id).collect();
        self.state.ui.after_save.refused.extend(conflicts);
        self.finish_writes()
    }

    fn finish_write(&mut self, path: &Path) {
        let writing = &mut self.state.ui.after_save.writing;
        if let Some(at) = writing.iter().position(|writing| writing == path) {
            writing.remove(at);
        }
    }

    /// 该写的都写完后，先问没写进去的，再接着做保存之后的事。
    fn finish_writes(&mut self) -> DispatchResult {
        if !self.state.ui.after_save.writing.is_empty() {
            return DispatchResult::changed(false);
        }
        let after = std::mem::take(&mut self.state.ui.after_save);
        match after.then {
            then if !after.refused.is_empty() => {
                self.save_tabs(after.refused, Vec::new(), then.map(Box::new))
            }
            Some(then) => self.go_on(then),
            None => DispatchResult::changed(false),
        }
    }

    /// 该写的都写完了，接着做 `then`。写盘的时候又改了的，再问一次。
    fn go_on(&mut self, then: PendingAction) -> DispatchResult {
        let unsaved = self.unsaved_tabs(|id| match &then {
            PendingAction::CloseTabs { tab_ids, .. } => tab_ids.contains(&id),
            _ => true,
        });
        self.ask_to_save(unsaved, then)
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
