use super::*;
use crate::core::event::KeyCode;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::{
    EditorConfig, LspFoldingRange, LspInlayHint, LspPosition, LspPositionEncoding, LspRange,
    LspTextEdit, LspWorkspaceEdit, LspWorkspaceFileEdit,
};
use crate::kernel::state::{
    ContextMenuRequest, EditorTarget, PendingAction, PendingEditorNavigation,
};
use crate::models::{FileTree, LoadState, NodeKind, Selection};
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Instant;
use tempfile::tempdir;

fn new_store() -> Store {
    let root = std::env::temp_dir();
    let tree = FileTree::new(root.clone());
    Store::new(AppState::new(root, tree, EditorConfig::default()))
}

#[test]
fn explorer_dir_changed_triggers_dir_reload_when_loaded() {
    use crate::kernel::services::ports::DirEntryInfo;

    let dir = tempdir().expect("create tempdir");
    let root = dir.path().to_path_buf();
    let mut tree = FileTree::new(root.clone());
    let docs_id = tree
        .insert_child(tree.root(), OsString::from("docs"), NodeKind::Dir)
        .expect("insert docs");
    tree.set_load_state(docs_id, LoadState::Loaded);
    tree.insert_child(docs_id, OsString::from("gone.md"), NodeKind::File);
    tree.expand(docs_id);

    let docs_path = root.join("docs");
    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));

    let result = store.dispatch(Action::ExplorerDirChanged {
        path: docs_path.clone(),
    });
    assert!(
        result
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::LoadDir(path) if path == &docs_path)),
        "dir changed should request load_dir effect"
    );

    let docs_row = store
        .state
        .explorer
        .rows
        .iter()
        .find(|row| row.name == "docs")
        .expect("docs row visible");
    assert_eq!(docs_row.load_state, LoadState::Loading);

    let _ = store.dispatch(Action::DirLoaded {
        path: docs_path.clone(),
        entries: vec![DirEntryInfo {
            name: "api.yaml".to_string(),
            is_dir: false,
        }],
    });

    assert!(store
        .state
        .explorer
        .node_id_for_path(docs_path.join("api.yaml").as_path())
        .is_some());
    let deleted = docs_path.join("gone.md");
    assert!(store.state.explorer.node_id_for_path(&deleted).is_none());

    let docs_row = store
        .state
        .explorer
        .rows
        .iter()
        .find(|row| row.name == "docs")
        .expect("docs row visible");
    assert_eq!(docs_row.load_state, LoadState::Loaded);
}

#[test]
fn escape_is_noop_when_idle_in_editor() {
    let mut store = new_store();
    store.state.ui.focus = FocusTarget::Editor;

    let result = store.dispatch(Action::RunCommand(Command::Escape));

    // Esc with nothing to dismiss must be a no-op — never open settings.
    assert!(result.effects.is_empty());
    assert!(!result.state_changed);
}

#[test]
fn escape_closes_command_line_first() {
    let mut store = new_store();
    let _ = store.dispatch(Action::RunCommand(Command::OpenCommandLine));
    let _ = store.dispatch(Action::CommandLineAppend('x'));
    assert_eq!(store.state.ui.focus, FocusTarget::CommandLine);

    let result = store.dispatch(Action::RunCommand(Command::Escape));

    assert!(result.effects.is_empty());
    assert!(result.state_changed);
    assert!(!store.state.ui.command_line.active);
    assert!(store.state.ui.command_line.input.is_empty());
    assert_eq!(store.state.ui.focus, FocusTarget::Editor);
}

#[test]
fn an_unknown_command_is_reported() {
    let mut store = new_store();
    let _ = store.dispatch(Action::RunCommand(Command::OpenCommandLine));
    for ch in "zzz".chars() {
        let _ = store.dispatch(Action::CommandLineAppend(ch));
    }
    let _ = store.dispatch(Action::RunCommand(Command::CommandLineConfirm));
    let notice = store.state.ui.notice.as_ref().unwrap();
    assert_eq!(notice.text, "No such command: zzz");
    assert!(!store.state.ui.command_line.active);
}

#[test]
fn escape_focuses_editor_when_in_other_panel() {
    let mut store = new_store();
    store.state.ui.focus = FocusTarget::Explorer;

    let result = store.dispatch(Action::RunCommand(Command::Escape));

    assert!(result.effects.is_empty());
    assert!(result.state_changed);
    assert_eq!(store.state.ui.focus, FocusTarget::Editor);
}

#[test]
fn escape_closes_editor_search_bar() {
    let mut store = new_store();
    store.state.ui.focus = FocusTarget::Editor;
    store.state.editor.pane_mut(0).unwrap().search_bar.visible = true;

    let result = store.dispatch(Action::RunCommand(Command::Escape));

    assert!(result.state_changed);
    assert!(!store.state.editor.pane(0).unwrap().search_bar.visible);
}

#[test]
fn escape_clears_editor_selection() {
    let mut store = new_store();
    store.state.ui.focus = FocusTarget::Editor;
    let path = store.state.workspace_root.join("test.txt");
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "hello".to_string(),
    }));
    let tab = store
        .state
        .editor
        .pane_mut(0)
        .unwrap()
        .active_tab_mut()
        .unwrap();
    tab.buffer
        .set_selection(Some(Selection::between((0, 0), (0, 2))));

    let result = store.dispatch(Action::RunCommand(Command::Escape));

    assert!(result.effects.is_empty());
    assert!(result.state_changed);
    assert!(store
        .state
        .editor
        .pane(0)
        .unwrap()
        .active_tab()
        .unwrap()
        .buffer
        .selection()
        .is_none());
}

#[test]
fn explorer_new_file_flow_creates_effect() {
    let mut store = new_store();
    let result = store.dispatch(Action::RunCommand(Command::ExplorerNewFile));
    assert!(result.effects.is_empty());
    assert!(store.state.ui.input_dialog.visible);

    let _ = store.dispatch(Action::InputDialogAppend('x'));
    let result = store.dispatch(Action::InputDialogAccept);
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::CreateFile(path)] if path.ends_with("x")
    ));
    assert!(!store.state.ui.input_dialog.visible);
}

#[test]
fn explorer_move_path_rejects_out_of_workspace_paths() {
    let ws = tempdir().unwrap();
    let outside = tempdir().unwrap();

    let root = ws.path().to_path_buf();
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));

    let result = store.dispatch(Action::ExplorerMovePath {
        from: outside.path().join("from.txt"),
        to: root.join("to.txt"),
    });
    assert!(result.effects.is_empty());

    let result = store.dispatch(Action::ExplorerMovePath {
        from: root.join("from2.txt"),
        to: outside.path().join("to2.txt"),
    });
    assert!(result.effects.is_empty());
}

#[test]
fn pending_file_operations_stay_inside_the_workspace() {
    let ws = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let root = ws.path().to_path_buf();
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));

    let path = outside.path().join("x.txt");
    for pending in [
        PendingAction::DeletePath { path: path.clone() },
        PendingAction::RenamePath {
            from: path,
            to: root.join("dst.txt"),
            overwrite: true,
        },
    ] {
        let _ = store.open_confirm_dialog("?".to_string(), [(KeyCode::Enter, "Do it", pending)]);
        let result = store.dispatch(Action::ConfirmDialogChoose(0));
        assert!(result.effects.is_empty());
    }
}

#[test]
fn explorer_context_menu_root_items_include_disabled_actions() {
    let mut store = new_store();

    let result = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Explorer { tree_row: None },
        x: 10,
        y: 5,
    });

    assert!(result.effects.is_empty());
    assert!(result.state_changed);
    assert!(store.state.ui.context_menu.visible);

    let items = &store.state.ui.context_menu.items;
    assert!(matches!(
        items.first(),
        Some(item) if item.label == "New File" && item.is_selectable()
    ));
    assert!(matches!(
        items.get(1),
        Some(item) if item.label == "New Folder" && item.is_selectable()
    ));
    assert!(items.iter().any(|item| item.is_separator()));
    assert!(items
        .iter()
        .any(|item| item.label == "Rename" && !item.is_selectable()));
}

#[test]
fn explorer_context_menu_confirm_rename_opens_rename_dialog() {
    let root = std::env::temp_dir();
    let mut tree = FileTree::new(root.clone());
    let file_id = tree
        .insert_child(
            tree.root(),
            OsString::from("a.txt"),
            crate::models::NodeKind::File,
        )
        .unwrap();

    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));
    let tree_row = store
        .state
        .explorer
        .rows
        .iter()
        .position(|row| row.id == file_id)
        .unwrap();

    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Explorer {
            tree_row: Some(tree_row),
        },
        x: 10,
        y: 5,
    });

    let rename_index = store
        .state
        .ui
        .context_menu
        .items
        .iter()
        .position(|item| item.label == "Rename")
        .expect("rename item exists");

    let _ = store.dispatch(Action::ContextMenuSetSelected {
        index: rename_index,
    });
    let result = store.dispatch(Action::ContextMenuConfirm);
    assert!(result.effects.is_empty());
    assert!(store.state.ui.input_dialog.visible);
    assert!(matches!(
        store.state.ui.input_dialog.kind,
        Some(InputDialogKind::ExplorerRename { .. })
    ));

    store.state.ui.input_dialog.value = "b.txt".to_string();
    store.state.ui.input_dialog.cursor = store.state.ui.input_dialog.value.len();
    let result = store.dispatch(Action::InputDialogAccept);
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::RenamePath {
            from,
            to,
            overwrite: false
        }]
            if from == &root.join("a.txt") && to == &root.join("b.txt")
    ));
}

#[test]
fn explorer_context_menu_confirm_copy_path_sets_clipboard_text() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let mut tree = FileTree::new(root.clone());
    let file_id = tree
        .insert_child(
            tree.root(),
            OsString::from("a.txt"),
            crate::models::NodeKind::File,
        )
        .unwrap();

    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));
    let tree_row = store
        .state
        .explorer
        .rows
        .iter()
        .position(|row| row.id == file_id)
        .unwrap();

    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Explorer {
            tree_row: Some(tree_row),
        },
        x: 10,
        y: 5,
    });

    let copy_path_index = store
        .state
        .ui
        .context_menu
        .items
        .iter()
        .position(|item| item.label == "Copy Path")
        .expect("copy path item exists");

    let _ = store.dispatch(Action::ContextMenuSetSelected {
        index: copy_path_index,
    });
    let result = store.dispatch(Action::ContextMenuConfirm);

    assert!(result.state_changed);
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::SetClipboardText(text)] if text == &root.join("a.txt").to_string_lossy()
    ));
}

#[test]
fn explorer_context_menu_confirm_copy_relative_path_sets_clipboard_text() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let mut tree = FileTree::new(root.clone());
    let file_id = tree
        .insert_child(
            tree.root(),
            OsString::from("a.txt"),
            crate::models::NodeKind::File,
        )
        .unwrap();

    let mut store = Store::new(AppState::new(root, tree, EditorConfig::default()));
    let tree_row = store
        .state
        .explorer
        .rows
        .iter()
        .position(|row| row.id == file_id)
        .unwrap();

    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Explorer {
            tree_row: Some(tree_row),
        },
        x: 10,
        y: 5,
    });

    let copy_rel_index = store
        .state
        .ui
        .context_menu
        .items
        .iter()
        .position(|item| item.label == "Copy Relative Path")
        .expect("copy relative path item exists");

    let _ = store.dispatch(Action::ContextMenuSetSelected {
        index: copy_rel_index,
    });
    let result = store.dispatch(Action::ContextMenuConfirm);

    assert!(result.state_changed);
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::SetClipboardText(text)] if text == "a.txt"
    ));
}

#[test]
fn copying_with_location_names_the_file_within_the_workspace() {
    let mut store = new_store();
    let nothing_open = store.dispatch(Action::RunCommand(Command::CopyWithLocation));
    assert!(nothing_open.effects.is_empty() && store.state.ui.notice.is_none());

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: store.state.workspace_root.join("src/a.rs"),
        content: "fn a() {}\n".to_string(),
    }));
    let result = store.dispatch(Action::RunCommand(Command::CopyWithLocation));
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::SetClipboardText(text)] if text == "src/a.rs:1\n```rust\nfn a() {}\n```\n"
    ));
    let notice = store.state.ui.notice.as_ref().unwrap();
    assert_eq!(notice.text, "Copied src/a.rs:1");
    assert!(!notice.is_error);
}

#[test]
fn editor_area_context_menu_open_sets_items() {
    let mut store = new_store();
    store.state.ui.focus = FocusTarget::Editor;

    let result = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::EditorArea { pane: 0 },
        x: 10,
        y: 5,
    });

    assert!(result.effects.is_empty());
    assert!(result.state_changed);
    assert!(store.state.ui.context_menu.visible);
    let labels = store
        .state
        .ui
        .context_menu
        .items
        .iter()
        .map(|item| item.label)
        .collect::<Vec<_>>();
    assert!(labels.contains(&"Copy"));
    assert!(labels.contains(&"Paste"));
    assert!(labels.contains(&"Go to Definition"));
    assert_eq!(
        store.state.ui.context_menu.request,
        Some(ContextMenuRequest::EditorArea { pane: 0 })
    );
}

#[test]
fn tab_context_menu_confirm_close_closes_tab_when_clean() {
    let mut store = new_store();
    store.state.ui.focus = FocusTarget::Editor;

    let path = store.state.workspace_root.join("tab.txt");
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "hello".to_string(),
    }));
    assert!(!store.state.editor.pane(0).unwrap().tabs[0].dirty);

    let tab = store.state.editor.pane(0).unwrap().tabs[0].id;
    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Tab { pane: 0, tab },
        x: 10,
        y: 5,
    });

    let close_index = store
        .state
        .ui
        .context_menu
        .items
        .iter()
        .position(|item| item.label == "Close")
        .expect("close item exists");
    let _ = store.dispatch(Action::ContextMenuSetSelected { index: close_index });
    let result = store.dispatch(Action::ContextMenuConfirm);

    assert!(result.effects.is_empty());
    assert!(result.state_changed);
    assert!(!store.state.ui.context_menu.visible);
    assert_eq!(store.state.editor.pane(0).unwrap().tabs.len(), 0);
}

#[test]
fn the_tab_menu_acts_on_its_tab_after_another_one_closes() {
    let mut store = new_store();
    for name in ["a.txt", "b.txt", "c.txt"] {
        let path = store.state.workspace_root.join(name);
        let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
            pane: 0,
            path,
            content: String::new(),
        }));
    }
    let ids: Vec<TabId> = store.state.editor.panes[0]
        .tabs
        .iter()
        .map(|tab| tab.id)
        .collect();
    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Tab {
            pane: 0,
            tab: ids[1],
        },
        x: 10,
        y: 5,
    });
    // 菜单开着时，前面一个刚存完，关掉了。
    let _ = store.close_tabs(0, vec![ids[0]]);
    assert_eq!(store.state.ui.context_menu.items[0].label, "Close");
    let _ = store.dispatch(Action::ContextMenuConfirm);
    let left: Vec<TabId> = store.state.editor.panes[0]
        .tabs
        .iter()
        .map(|tab| tab.id)
        .collect();
    assert_eq!(left, [ids[2]]);
}

#[test]
fn explorer_delete_confirm_produces_delete_effect() {
    let root = std::env::temp_dir();
    let mut tree = FileTree::new(root.clone());
    let file_id = tree
        .insert_child(
            tree.root(),
            OsString::from("to_delete.txt"),
            crate::models::NodeKind::File,
        )
        .unwrap();
    tree.set_selected(Some(file_id));

    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));
    let result = store.dispatch(Action::RunCommand(Command::ExplorerDelete));
    assert!(result.effects.is_empty());
    assert!(store.state.ui.confirm_dialog.is_some());

    let result = store.dispatch(Action::ConfirmDialogChoose(0));
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::DeletePath { path }] if path.ends_with("to_delete.txt")
    ));
}

#[test]
fn open_file_applies_pending_editor_nav_byte_offset_and_clears_it() {
    let mut store = new_store();
    let path = store.state.workspace_root.join("test.txt");
    let content = "a😀b".to_string();
    let byte_offset_after_emoji = "a😀".len();
    store.state.ui.pending_editor_nav = Some(PendingEditorNavigation {
        pane: 0,
        path: path.clone(),
        target: EditorTarget::ByteOffset(byte_offset_after_emoji),
    });

    let result = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content,
    }));

    assert!(result.state_changed);
    assert!(result.effects.is_empty());
    assert!(store.state.ui.pending_editor_nav.is_none());
    assert_eq!(
        store
            .state
            .editor
            .pane(0)
            .unwrap()
            .active_tab()
            .unwrap()
            .buffer
            .cursor(),
        (0, 2)
    );
}

#[test]
fn open_file_applies_pending_editor_nav_line_column_utf16_and_clears_it() {
    let mut store = new_store();
    let path = store.state.workspace_root.join("test.txt");
    store.state.ui.pending_editor_nav = Some(PendingEditorNavigation {
        pane: 0,
        path: path.clone(),
        target: EditorTarget::Lsp { line: 0, column: 3 },
    });

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "a😀b".to_string(),
    }));

    assert!(store.state.ui.pending_editor_nav.is_none());
    assert_eq!(
        store
            .state
            .editor
            .pane(0)
            .unwrap()
            .active_tab()
            .unwrap()
            .buffer
            .cursor(),
        (0, 2)
    );
}

#[test]
fn open_file_does_not_consume_pending_nav_for_other_path() {
    let mut store = new_store();
    let pending_path = store.state.workspace_root.join("pending.txt");
    store.state.ui.pending_editor_nav = Some(PendingEditorNavigation {
        pane: 0,
        path: pending_path,
        target: EditorTarget::ByteOffset(1),
    });

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: store.state.workspace_root.join("actual.txt"),
        content: "hello".to_string(),
    }));

    assert!(store.state.ui.pending_editor_nav.is_some());
    assert_eq!(
        store
            .state
            .editor
            .pane(0)
            .unwrap()
            .active_tab()
            .unwrap()
            .buffer
            .cursor(),
        (0, 0)
    );
}

#[test]
fn set_active_tab_syncs_explorer_selected_row_to_active_file() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let mut tree = FileTree::new(root.clone());
    let _a_id = tree
        .insert_child(
            tree.root(),
            OsString::from("a.java"),
            crate::models::NodeKind::File,
        )
        .unwrap();
    let _b_id = tree
        .insert_child(
            tree.root(),
            OsString::from("b.java"),
            crate::models::NodeKind::File,
        )
        .unwrap();
    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));

    let a_path = root.join("a.java");
    let b_path = root.join("b.java");

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: a_path.clone(),
        content: "class A {}".to_string(),
    }));
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: b_path.clone(),
        content: "class B {}".to_string(),
    }));

    let b_row = store
        .state
        .explorer
        .rows
        .iter()
        .position(|row| !row.is_dir && row.name.as_os_str() == OsStr::new("b.java"))
        .expect("b row");
    let _ = store.dispatch(Action::ExplorerClickRow {
        row: b_row,
        now: Instant::now(),
    });

    let selected_before = store
        .state
        .explorer
        .selected()
        .and_then(|id| store.state.explorer.path_and_kind_for(id))
        .map(|(path, _)| path);
    assert_eq!(selected_before.as_ref(), Some(&b_path));

    let a_index = store
        .state
        .editor
        .pane(0)
        .and_then(|pane| {
            pane.tabs
                .iter()
                .position(|tab| tab.path.as_ref() == Some(&a_path))
        })
        .expect("a tab index");
    let _ = store.dispatch(Action::Editor(EditorAction::SetActiveTab {
        pane: 0,
        index: a_index,
    }));

    let selected_after = store
        .state
        .explorer
        .selected()
        .and_then(|id| store.state.explorer.path_and_kind_for(id))
        .map(|(path, _)| path);
    assert_eq!(selected_after.as_ref(), Some(&a_path));
}

#[test]
fn lsp_workspace_edit_applies_to_open_tab() {
    let mut store = new_store();

    let path = store.state.workspace_root.join("test.rs");
    let content = "hello\nworld\n".to_string();

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content,
    }));

    let edit = LspWorkspaceEdit {
        changes: vec![LspWorkspaceFileEdit {
            version: None,
            path: path.clone(),
            edits: vec![LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 1,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 1,
                        character: 5,
                    },
                },
                new_text: "rust".to_string(),
            }],
        }],
        ..Default::default()
    };

    let _ = store.dispatch(Action::LspApplyWorkspaceEdit { edit });

    assert_eq!(
        store
            .state
            .editor
            .pane(0)
            .unwrap()
            .active_tab()
            .unwrap()
            .buffer
            .text(),
        "hello\nrust\n"
    );
}

#[test]
fn lsp_workspace_edit_schedules_file_edits_when_not_open() {
    let mut store = new_store();
    let path = store.state.workspace_root.join("test.rs");

    let edit = LspWorkspaceEdit {
        changes: vec![LspWorkspaceFileEdit {
            version: None,
            path: path.clone(),
            edits: vec![LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 0,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 0,
                    },
                },
                new_text: "x".to_string(),
            }],
        }],
        ..Default::default()
    };

    let result = store.dispatch(Action::LspApplyWorkspaceEdit { edit });

    assert!(!result.state_changed);
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::ApplyFileEdits { position_encoding, resource_ops, edits }]
            if *position_encoding == LspPositionEncoding::Utf16
                && resource_ops.is_empty()
                && edits.len() == 1
                && edits[0].path == path
    ));
}

#[test]
fn fuzz_workspace_edit_application_does_not_break_cursor_invariants() {
    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next_u32(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 & 0xFFFF_FFFF) as u32
        }

        fn gen_range(&mut self, upper: u32) -> u32 {
            if upper == 0 {
                return 0;
            }
            self.next_u32() % upper
        }
    }

    fn assert_cursor_invariants(tab: &crate::kernel::editor::EditorTabState) {
        let (row, col) = tab.buffer.cursor();
        let total_lines = tab.buffer.len_lines().max(1);
        assert!(row < total_lines);
        assert!(col <= tab.buffer.line_grapheme_len(row));
    }

    let mut store = new_store();
    let path = store.state.workspace_root.join("main.rs");
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "line0\nline1\nline2\n".to_string(),
    }));

    let mut rng = Rng::new(0x0BAD_5EED);

    const STEPS: usize = 300;
    for _ in 0..STEPS {
        let edits_len = 1 + rng.gen_range(3) as usize;
        let mut edits = Vec::with_capacity(edits_len);
        for _ in 0..edits_len {
            let huge = rng.gen_range(10) == 0;
            let start_line = if huge { u32::MAX } else { rng.gen_range(8) };
            let start_col = if huge { u32::MAX } else { rng.gen_range(32) };
            let end_line = if huge { 0 } else { rng.gen_range(8) };
            let end_col = if huge { 0 } else { rng.gen_range(32) };

            let new_text = match rng.gen_range(7) {
                0 => String::new(),
                1 => "x".to_string(),
                2 => "😀".to_string(),
                3 => "y\n".to_string(),
                4 => "中".to_string(),
                5 => "\r\n".to_string(),
                _ => "_".to_string(),
            };

            edits.push(LspTextEdit {
                range: LspRange {
                    start: LspPosition {
                        line: start_line,
                        character: start_col,
                    },
                    end: LspPosition {
                        line: end_line,
                        character: end_col,
                    },
                },
                new_text,
            });
        }

        let _ = store.dispatch(Action::LspApplyWorkspaceEdit {
            edit: LspWorkspaceEdit {
                changes: vec![LspWorkspaceFileEdit {
                    version: None,
                    path: path.clone(),
                    edits,
                }],
                ..Default::default()
            },
        });

        let tab = store.state.editor.pane(0).unwrap().active_tab().unwrap();
        assert_cursor_invariants(tab);
    }
}

#[test]
fn reload_from_disk_emits_reload_request_from_active_tab() {
    let mut store = new_store();
    let path = store.state.workspace_root.join("reload_target.rs");

    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "fn main() {}\n".to_string(),
    }));

    let result = store.dispatch(Action::RunCommand(Command::ReloadFromDisk));

    let request = match result.effects.as_slice() {
        [Effect::ReloadFile(request)] => request,
        other => panic!("expected one ReloadFile effect, got {other:?}"),
    };
    assert_eq!(request.pane, 0);
    assert_eq!(request.path, path);
    assert_eq!(
        request.cause,
        crate::kernel::editor::ReloadCause::ManualCommand
    );
    assert_eq!(request.request_id, 1);
    assert!(!result.state_changed);
}

#[test]
fn explorer_context_menu_paste_emits_copy_effect() {
    let dir = tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let mut tree = FileTree::new(root.clone());
    let source_id = tree
        .insert_child(
            tree.root(),
            OsString::from("a.txt"),
            crate::models::NodeKind::File,
        )
        .unwrap();
    let target_dir_id = tree
        .insert_child(
            tree.root(),
            OsString::from("dir"),
            crate::models::NodeKind::Dir,
        )
        .unwrap();

    let mut store = Store::new(AppState::new(root.clone(), tree, EditorConfig::default()));
    let source_path = root.join("a.txt");
    assert!(store.state.explorer.set_clipboard(
        source_path.clone(),
        false,
        crate::kernel::state::ExplorerClipboardMode::Copy
    ));

    let tree_row = store
        .state
        .explorer
        .rows
        .iter()
        .position(|row| row.id == target_dir_id)
        .unwrap();

    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Explorer {
            tree_row: Some(tree_row),
        },
        x: 10,
        y: 5,
    });

    let paste_index = store
        .state
        .ui
        .context_menu
        .items
        .iter()
        .position(|item| item.label == "Paste")
        .expect("paste item exists");
    assert!(store.state.ui.context_menu.items[paste_index].is_selectable());

    let _ = store.dispatch(Action::ContextMenuSetSelected { index: paste_index });
    let result = store.dispatch(Action::ContextMenuConfirm);

    assert!(result.state_changed);
    assert!(matches!(
        result.effects.as_slice(),
        [Effect::CopyPath {
            from,
            to,
            overwrite: false
        }] if from == &source_path && to == &root.join("dir").join("a.txt")
    ));

    // Keep source node alive in tree setup to avoid accidental dead-code warnings.
    assert!(store
        .state
        .explorer
        .rows
        .iter()
        .any(|row| row.id == source_id));
}

#[test]
fn context_menu_move_selection_skips_disabled_entries() {
    let mut store = new_store();

    let _ = store.dispatch(Action::ContextMenuOpen {
        request: ContextMenuRequest::Explorer { tree_row: None },
        x: 10,
        y: 5,
    });

    assert_eq!(store.state.ui.context_menu.selected, 0);
    let _ = store.dispatch(Action::ContextMenuMoveSelection { delta: 1 });
    assert_eq!(store.state.ui.context_menu.selected, 1);

    let _ = store.dispatch(Action::ContextMenuMoveSelection { delta: 1 });
    let selected = store.state.ui.context_menu.selected;
    assert!(store.state.ui.context_menu.items[selected].is_selectable());
    assert!(
        selected > 2,
        "selection should skip separator/disabled rows"
    );
}

#[test]
fn explorer_clipboard_forgets_files_that_are_gone() {
    use crate::kernel::state::ExplorerClipboardMode::{Copy, Cut};
    let mut store = new_store();
    let path = store.state.workspace_root.join("a.txt");
    let renamed = store.state.workspace_root.join("b.txt");

    store
        .state
        .explorer
        .set_clipboard(path.clone(), false, Copy);
    let _ = store.dispatch(Action::ExplorerPathDeleted { path: path.clone() });
    assert!(store.state.explorer.clipboard().is_none());

    store.state.explorer.set_clipboard(path.clone(), false, Cut);
    let _ = store.dispatch(Action::ExplorerPathRenamed {
        from: path,
        to: renamed,
    });
    assert!(store.state.explorer.clipboard().is_none());
}

#[test]
fn reopened_file_gets_its_inlay_hints_and_folds_again() {
    let mut store = new_store();
    let path = store.state.workspace_root.join("a.rs");
    let zero = LspPosition {
        line: 0,
        character: 0,
    };
    for _ in 0..2 {
        let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
            pane: 0,
            path: path.clone(),
            content: "fn a() {\n    b();\n}\n".to_string(),
        }));
        let hints = store.dispatch(Action::LspInlayHints {
            path: path.clone(),
            version: 0,
            range: LspRange {
                start: zero,
                end: LspPosition {
                    line: 3,
                    character: 0,
                },
            },
            hints: vec![LspInlayHint {
                position: zero,
                label: ": hint".to_string(),
            }],
        });
        let folds = store.dispatch(Action::LspFoldingRanges {
            path: path.clone(),
            version: 0,
            ranges: vec![LspFoldingRange {
                start_line: 0,
                end_line: 2,
            }],
        });
        assert!(hints.state_changed && folds.state_changed);
        let _ = store.dispatch(Action::CloseTab { pane: 0, index: 0 });
    }
}

#[test]
fn a_renamed_tab_is_not_marked_as_deleted() {
    let mut store = new_store();
    let root = store.state.workspace_root.clone();
    let (from, to) = (root.join("a.rs"), root.join("b.rs"));
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: from.clone(),
        content: "a\n".to_string(),
    }));
    // 移走的那一下，监听文件的先说原来的位置没有了。
    let gone = EditorAction::FileExternallyDeleted { path: from.clone() };
    let _ = store.dispatch(Action::Editor(gone));
    let _ = store.dispatch(Action::ExplorerPathRenamed { from, to });
    let tab = store.state.active_tab().unwrap();
    assert_eq!(tab.disk_state, crate::kernel::editor::DiskState::InSync);
}

/// 把第一个字符换成 `X`；位置是照着打开着的第 `version` 版算的。
fn replace_first_char(path: &Path, version: u64) -> Action {
    let at = |character| LspPosition { line: 0, character };
    let edits = vec![LspTextEdit {
        range: LspRange {
            start: at(0),
            end: at(1),
        },
        new_text: "X".to_string(),
    }];
    let change = LspWorkspaceFileEdit {
        path: path.to_path_buf(),
        version: Some(version),
        edits,
    };
    let edit = LspWorkspaceEdit {
        changes: vec![change],
        ..Default::default()
    };
    Action::LspApplyWorkspaceEdit { edit }
}

#[test]
fn edits_worked_out_for_an_older_text_are_not_applied() {
    let mut store = new_store();
    let path = store.state.workspace_root.join("a.rs");
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "ab".to_string(),
    }));
    let version = store.state.active_tab().unwrap().edit_version;
    let _ = store.dispatch(Action::RunCommand(Command::InsertChar('1')));
    let text = |store: &Store| store.state.active_tab().unwrap().buffer.text();

    let _ = store.dispatch(replace_first_char(&path, version));
    assert_eq!(text(&store), "1ab");
    assert!(store.state.ui.notice.take().is_some());
    let _ = store.dispatch(replace_first_char(&path, version + 1));
    assert_eq!(text(&store), "Xab");
    assert!(store.state.ui.notice.is_none());

    // 问的时候还开着，答复到了却已经关掉的，磁盘上的也不能改。
    let closed = store.state.workspace_root.join("b.rs");
    let result = store.dispatch(replace_first_char(&closed, 1));
    assert!(result.effects.is_empty() && store.state.ui.notice.is_some());
}

#[test]
fn symbols_from_every_server_are_listed_together() {
    let mut store = new_store();
    let found = |name: &str| crate::kernel::SymbolItem {
        name: name.to_string(),
        detail: None,
        kind: 0,
        level: 0,
        path: PathBuf::from("a.rs"),
        line: 0,
        column: 0,
    };
    let names = |store: &Store| {
        let items = store.state.symbols.items().iter();
        items.map(|item| item.name.clone()).collect::<Vec<_>>()
    };
    let _ = store.dispatch(Action::RunCommand(Command::LspWorkspaceSymbols));
    store.state.ui.input_dialog.value = "x".to_string();
    let _ = store.dispatch(Action::InputDialogAccept);
    for items in [vec![found("a")], vec![], vec![found("b")]] {
        let _ = store.dispatch(Action::LspWorkspaceSymbols { items });
    }
    assert_eq!(names(&store), ["a", "b"]);

    // 又去看当前文件的了，晚到的不能混进来。
    store.state.symbols_are_global = false;
    let items = vec![found("c")];
    let _ = store.dispatch(Action::LspSymbols { items });
    let items = vec![found("d")];
    let _ = store.dispatch(Action::LspWorkspaceSymbols { items });
    assert_eq!(names(&store), ["c"]);
}

#[test]
fn a_file_renamed_by_the_server_keeps_its_path_until_that_is_done() {
    use crate::kernel::services::ports::LspResourceOp;
    let mut store = new_store();
    let root = store.state.workspace_root.clone();
    let (from, to) = (root.join("foo.rs"), root.join("bar.rs"));
    for path in [&to, &from] {
        let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
            pane: 0,
            path: path.clone(),
            content: "foo".to_string(),
        }));
    }
    let version = store.state.active_tab().unwrap().edit_version;
    let Action::LspApplyWorkspaceEdit { mut edit } = replace_first_char(&from, version) else {
        unreachable!();
    };
    edit.resource_ops = vec![LspResourceOp::RenameFile {
        old_path: from.clone(),
        new_path: to.clone(),
        overwrite: false,
        ignore_if_exists: false,
    }];
    let result = store.dispatch(Action::LspApplyWorkspaceEdit { edit });
    assert!(matches!(
        &result.effects[..],
        [Effect::ApplyFileEdits { .. }]
    ));
    let tabs = store.state.editor.panes[0].tabs.iter();
    let tabs = tabs.map(|tab| (tab.path.as_ref().unwrap(), tab.buffer.text()));
    // 磁盘上可能改不了名：那里已经有别的文件。
    let expected = [(&to, "foo".to_string()), (&from, "Xoo".to_string())];
    assert_eq!(tabs.collect::<Vec<_>>(), expected);
}
