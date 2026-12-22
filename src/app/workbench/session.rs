//! 重新打开工作区时，接着打开上次关掉时的标签页。

use super::settings::settings_enabled;
use super::Workbench;
use crate::core::Command;
use crate::kernel::services::adapters::{SavedSession, SavedTab};
use crate::kernel::EditorAction;
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct SessionState {
    /// 设置里的开关。
    pub(super) is_enabled: bool,
    /// 退出时记到哪里。上次的标签页还没打开时没有，免得刚启动就退出，把记录冲掉。
    storage: Option<PathBuf>,
}

impl Workbench {
    /// 直接打开某个文件时不要调用：那时既不恢复，也不改动这个工作区原来的记录。
    pub fn restore_session(&mut self) {
        let is_enabled = settings_enabled() && self.session.is_enabled;
        if let Some(storage) = SavedSession::default_storage().filter(|_| is_enabled) {
            self.restore_session_from(storage);
        }
    }

    fn restore_session_from(&mut self, storage: PathBuf) {
        let root = &self.store.state().workspace_root;
        self.runtime
            .load_session(SavedSession::load(&storage, root), storage);
    }

    /// 上次的标签页恢复过，退出时也会记下来。
    pub fn remembers_session(&self) -> bool {
        self.session.storage.is_some()
    }

    pub(super) fn show_session(
        &mut self,
        storage: PathBuf,
        tabs: Vec<(SavedTab, String)>,
        active: Option<PathBuf>,
    ) {
        self.session.storage = Some(storage);
        if tabs.is_empty() {
            return;
        }
        let pane = self.active_editor_pane();
        for (tab, content) in tabs {
            self.dispatch_editor(EditorAction::OpenFile {
                pane,
                path: tab.path,
                content,
            });
            self.dispatch_editor(EditorAction::RestoreView {
                pane,
                cursor: tab.cursor,
                top: tab.top,
            });
        }
        let tabs = &self.store.state().editor.panes[pane].tabs;
        if let Some(index) = tabs.iter().position(|tab| tab.path == active) {
            self.dispatch_editor(EditorAction::SetActiveTab { pane, index });
        }
        self.run_command(Command::FocusEditor);
    }

    pub(super) fn save_session(&self) {
        let Some(storage) = &self.session.storage else {
            return;
        };
        let state = self.store.state();
        let tabs = state.editor.panes.iter().flat_map(|pane| &pane.tabs);
        let tabs = tabs.filter_map(|tab| {
            Some(SavedTab {
                path: tab.path.clone()?,
                cursor: tab.buffer.cursor(),
                top: tab.viewport.line_offset,
            })
        });
        let session = SavedSession {
            tabs: tabs.collect(),
            active: state.active_tab().and_then(|tab| tab.path.clone()),
        };
        session.save(storage, &state.workspace_root);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/workbench/session.rs"]
mod tests;
