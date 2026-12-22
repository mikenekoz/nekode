use crate::core::edit::Motion;
use crate::core::Command;
use crate::kernel::services::ports::{EditorConfig, LspCodeAction};
use crate::kernel::{Action, AppState, EditorAction, Effect, FocusTarget, LocationItem, Store};
use crate::models::FileTree;
use std::path::PathBuf;

fn store() -> Store {
    let root = PathBuf::from("/ws");
    let tree = FileTree::new(root.clone());
    Store::new(AppState::new(root, tree, EditorConfig::default()))
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn input(store: &mut Store, text: &str) -> Vec<Effect> {
    store
        .dispatch(Action::OverlayInput(text.to_string()))
        .effects
}

#[test]
fn a_found_file_opens_at_the_given_line() {
    let mut store = store();
    let effects = run(&mut store, Command::OpenFile);
    assert!(matches!(effects.as_slice(), [Effect::ListFiles { .. }]));
    let files = ["src/main.rs", "README.md"].map(String::from).to_vec();
    let _ = store.dispatch(Action::FilesListed(files));

    input(&mut store, "main:7");
    let effects = run(&mut store, Command::SearchResultsOpenSelected);
    let opened = PathBuf::from("/ws/src/main.rs");
    assert!(matches!(effects.as_slice(), [Effect::LoadFile(path)] if *path == opened));
    assert_eq!(store.state().ui.focus, FocusTarget::Editor);
    assert!(!store.state().ui.overlay.is_visible());
    let waiting = store.state().ui.pending_editor_nav.as_ref();
    assert_eq!(waiting.map(|nav| &nav.path), Some(&opened));
}

#[test]
fn deleting_the_whole_query_clears_the_search() {
    let mut store = store();
    run(&mut store, Command::FocusSearch);
    let effects = input(&mut store, "ab");
    assert!(matches!(
        effects.as_slice(),
        [Effect::StartGlobalSearch { .. }]
    ));
    let effects = run(&mut store, Command::OverlayBackspace);
    assert!(matches!(
        effects.as_slice(),
        [Effect::StartGlobalSearch { .. }]
    ));
    assert_eq!(store.state().search.query, "a");
    let effects = run(&mut store, Command::OverlayBackspace);
    assert!(matches!(effects.as_slice(), [Effect::CancelGlobalSearch]));
    assert!(!store.state().search.searching);
}

#[test]
fn searching_with_a_selection_looks_for_it() {
    let mut store = store();
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("/ws/a.txt"),
        content: "one two\nthree".to_string(),
    }));
    run(&mut store, Command::Select(Motion::WordRight, 1));
    let effects = run(&mut store, Command::FocusSearch);
    assert_eq!(store.state().search.query.trim(), "one");
    assert!(matches!(
        effects.as_slice(),
        [Effect::StartGlobalSearch { .. }]
    ));

    // 选了多行就不拿来搜索。
    store = self::store();
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("/ws/a.txt"),
        content: "one two\nthree".to_string(),
    }));
    run(&mut store, Command::SelectAll);
    assert!(run(&mut store, Command::FocusSearch).is_empty());
}

#[test]
fn a_list_closes_as_soon_as_something_else_has_the_focus() {
    let mut store = store();
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("/ws/a.rs"),
        content: "one\ntwo".to_string(),
    }));
    let actions = Action::LspCodeActions {
        items: vec![LspCodeAction {
            title: "Fix".to_string(),
            kind: None,
            is_preferred: false,
            edit: None,
            command: None,
        }],
    };
    let places = Action::LspReferences {
        items: vec![LocationItem {
            path: PathBuf::from("/ws/a.rs"),
            line: 1,
            column: 0,
        }],
    };
    let leaving = [
        (
            actions,
            Command::SearchResultsOpenSelected,
            FocusTarget::Editor,
        ),
        (
            places.clone(),
            Command::SearchResultsOpenSelected,
            FocusTarget::Editor,
        ),
        (
            places.clone(),
            Command::OpenCommandLine,
            FocusTarget::CommandLine,
        ),
        (places, Command::FocusEditor, FocusTarget::Editor),
    ];
    for (list, command, focus) in leaving {
        let _ = store.dispatch(list);
        assert!(store.state().ui.overlay.is_visible());
        let name = format!("{command:?}");
        run(&mut store, command);
        assert!(!store.state().ui.overlay.is_visible(), "{name}");
        assert_eq!(store.state().ui.focus, focus, "{name}");
        run(&mut store, Command::Escape);
    }
}
