use super::*;
use crate::kernel::services::ports::{
    EditorConfig, LspFoldingRange, LspInlayHint, LspPosition, LspRange,
};
use crate::models::FileTree;
use std::ffi::OsString;

fn store_with_rust_file() -> (Store, PathBuf) {
    let root = std::env::temp_dir();
    let tree = FileTree::new_with_root_for_test(OsString::from("root"), root.clone());
    let path = root.join("lsp_results.rs");
    let state = AppState::new(root, tree, EditorConfig::default());
    let mut store = Store::new(state);
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "fn a() {\n    let x = 1;\n}\n".to_string(),
    }));
    (store, path)
}

fn tab(store: &Store) -> &crate::kernel::editor::EditorTabState {
    store.state.editor.pane(0).unwrap().active_tab().unwrap()
}

fn hints_action(store: &Store, path: &Path, hints: &[(u32, u32, &str)]) -> Action {
    Action::LspInlayHints {
        path: path.to_path_buf(),
        version: tab(store).edit_version,
        range: LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 3,
                character: 0,
            },
        },
        hints: hints
            .iter()
            .map(|&(line, character, label)| LspInlayHint {
                position: LspPosition { line, character },
                label: label.to_string(),
                padding_left: false,
                padding_right: false,
            })
            .collect(),
    }
}

#[test]
fn inlay_hints_are_ordered_by_column_then_label() {
    let (mut store, path) = store_with_rust_file();
    let action = hints_action(&store, &path, &[(1, 12, "z12"), (1, 4, "b4"), (1, 4, "a4")]);
    assert!(store.dispatch(action).state_changed);
    assert_eq!(tab(&store).inlay_hint_line(1).unwrap(), ["a4", "b4", "z12"]);
}

#[test]
fn identical_inlay_hints_are_a_noop() {
    let (mut store, path) = store_with_rust_file();
    let first = hints_action(&store, &path, &[(1, 9, ": i32")]);
    let second = hints_action(&store, &path, &[(1, 9, ": i32")]);
    assert!(store.dispatch(first).state_changed);
    assert!(!store.dispatch(second).state_changed);
}

#[test]
fn folding_ranges_reach_the_tab_and_repeat_is_a_noop() {
    let (mut store, path) = store_with_rust_file();
    let version = tab(&store).edit_version;
    let action = || Action::LspFoldingRanges {
        path: path.clone(),
        version,
        ranges: vec![LspFoldingRange {
            start_line: 0,
            end_line: 2,
        }],
    };
    assert!(tab(&store).fold_marker_char(0).is_none());
    assert!(store.dispatch(action()).state_changed);
    assert!(tab(&store).fold_marker_char(0).is_some());
    assert!(!store.dispatch(action()).state_changed);
}

#[test]
fn results_for_an_old_version_are_dropped() {
    let (mut store, path) = store_with_rust_file();
    let stale = hints_action(&store, &path, &[(1, 9, ": i32")]);
    let _ = store.dispatch(Action::RunCommand(Command::InsertChar('x')));
    let _ = store.dispatch(stale);
    assert!(tab(&store).inlay_hint_line(1).is_none());
}
