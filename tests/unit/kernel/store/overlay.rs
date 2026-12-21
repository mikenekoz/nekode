use crate::core::Command;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{Action, AppState, Effect, FocusTarget, Store};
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
    let searched = |effects: &[Effect]| match effects {
        [Effect::StartGlobalSearch { pattern, .. }] => Some(pattern.clone()),
        _ => None,
    };
    assert_eq!(searched(&effects).as_deref(), Some("ab"));
    let effects = run(&mut store, Command::OverlayBackspace);
    assert_eq!(searched(&effects).as_deref(), Some("a"));
    let effects = run(&mut store, Command::OverlayBackspace);
    assert!(effects.is_empty());
    assert!(!store.state().search.searching);
}
