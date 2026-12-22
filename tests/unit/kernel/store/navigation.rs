use crate::core::Command;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{Action, AppState, EditorAction, Effect, Store};
use crate::models::FileTree;
use std::path::{Path, PathBuf};

fn path(name: &str) -> PathBuf {
    Path::new("/ws").join(name)
}

fn store_with(files: &[(&str, &str)]) -> Store {
    let root = PathBuf::from("/ws");
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root, tree, EditorConfig::default()));
    for (name, content) in files {
        open(&mut store, path(name), content);
    }
    store
}

fn open(store: &mut Store, path: PathBuf, content: &str) {
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path,
        content: content.to_string(),
    }));
}

fn go_to_line(store: &mut Store, line: usize, column: Option<usize>) {
    let _ = store.dispatch(Action::RunCommand(Command::GoToLine { line, column }));
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

/// 当前文件名和光标位置。
fn here(store: &Store) -> (String, (usize, usize)) {
    let tab = store.state().active_tab().expect("tab");
    (tab.title.clone(), tab.buffer.cursor())
}

#[test]
fn a_line_without_a_column_goes_to_its_first_character() {
    let mut store = store_with(&[("a", "one\n\t two\nthree")]);
    go_to_line(&mut store, 2, None);
    assert_eq!(here(&store).1, (1, 2));
    go_to_line(&mut store, 1, Some(3));
    assert_eq!(here(&store).1, (0, 2));
    go_to_line(&mut store, 999, None);
    assert_eq!(here(&store).1, (2, 0));
}

#[test]
fn going_back_returns_to_where_the_jump_started() {
    let mut store = store_with(&[("b", "1\n2\n3"), ("a", "1\n2\n3")]);
    go_to_line(&mut store, 3, None);
    let to_b = Action::LspDefinition {
        path: path("b"),
        line: 1,
        column: 0,
    };
    let _ = store.dispatch(to_b);
    assert_eq!(here(&store), ("b".to_string(), (1, 0)));

    run(&mut store, Command::JumpBack);
    assert_eq!(here(&store), ("a".to_string(), (2, 0)));
    run(&mut store, Command::JumpBack);
    assert_eq!(here(&store), ("a".to_string(), (0, 0)));
    run(&mut store, Command::JumpForward);
    run(&mut store, Command::JumpForward);
    assert_eq!(here(&store), ("b".to_string(), (1, 0)));
}

#[test]
fn a_closed_file_is_loaded_again_before_going_back_to_it() {
    let mut store = store_with(&[("b", "1\n2"), ("a", "1\n2")]);
    go_to_line(&mut store, 2, None);
    let to_b = Action::LspDefinition {
        path: path("b"),
        line: 0,
        column: 0,
    };
    let _ = store.dispatch(to_b);
    let _ = store.dispatch(Action::CloseTab { pane: 0, index: 1 });

    let effects = run(&mut store, Command::JumpBack);
    assert!(matches!(effects.as_slice(), [Effect::LoadFile(loaded)] if *loaded == path("a")));
    open(&mut store, path("a"), "1\n2");
    assert_eq!(here(&store), ("a".to_string(), (1, 0)));
}

#[test]
fn a_target_off_screen_ends_up_in_the_middle() {
    let mut store = store_with(&[("a", &"line\n".repeat(200))]);
    let size = EditorAction::SetViewportSize {
        pane: 0,
        width: 80,
        height: 20,
    };
    let _ = store.dispatch(Action::Editor(size));
    let top = |store: &Store| store.state().active_tab().unwrap().viewport.line_offset;
    go_to_line(&mut store, 101, None);
    assert_eq!(top(&store), 90);
    go_to_line(&mut store, 109, None);
    assert_eq!(top(&store), 90, "already visible");
}

#[test]
fn going_back_finds_a_renamed_file() {
    let mut store = store_with(&[("b", "1\n2"), ("src/a", "1\n2")]);
    let _ = store.dispatch(Action::LspDefinition {
        path: path("b"),
        line: 1,
        column: 0,
    });
    assert_eq!(here(&store).0, "b");
    let _ = store.dispatch(Action::ExplorerPathRenamed {
        from: path("src"),
        to: path("lib"),
    });
    let effects = run(&mut store, Command::JumpBack);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(here(&store).0, "a");
}
