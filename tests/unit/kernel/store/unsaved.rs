use super::*;
use crate::core::Command;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{Action, AppState, EditorAction, Store};
use crate::models::FileTree;
use std::path::PathBuf;

const ROOT: &str = "/ws";

fn path(name: &str) -> PathBuf {
    Path::new(ROOT).join(name)
}

/// 打开这些文件，每个都输入一个字符。
fn store_with_unsaved(names: &[&str]) -> Store {
    let tree = FileTree::new(PathBuf::from(ROOT));
    let state = AppState::new(PathBuf::from(ROOT), tree, EditorConfig::default());
    let mut store = Store::new(state);
    for name in names {
        let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
            pane: 0,
            path: path(name),
            content: String::new(),
        }));
        run(&mut store, Command::InsertChar('x'));
    }
    store
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn choose(store: &mut Store, label: &str) -> Vec<Effect> {
    let dialog = store.state().ui.confirm_dialog.as_ref().expect("dialog");
    let index = dialog.choices.iter().position(|c| c.label == label);
    let index = index.expect("choice");
    store.dispatch(Action::ConfirmDialogChoose(index)).effects
}

fn written(effects: &[Effect]) -> Vec<PathBuf> {
    let path = |effect: &Effect| match effect {
        Effect::WriteFile { path, .. } => Some(path.clone()),
        _ => None,
    };
    effects.iter().filter_map(path).collect()
}

/// 告诉 store 写盘的结果，`effects` 是要求写盘的那一批。
fn finish_writing(store: &mut Store, effects: Vec<Effect>, success: bool) -> Vec<Effect> {
    let mut next = Vec::new();
    for effect in effects {
        let Effect::WriteFile {
            pane,
            path,
            revision,
            ..
        } = effect
        else {
            continue;
        };
        let saved = EditorAction::Saved {
            pane,
            path,
            success,
            revision,
        };
        next.extend(store.dispatch(Action::Editor(saved)).effects);
    }
    next
}

fn open_tabs(store: &Store) -> usize {
    store.state().editor.pane(0).unwrap().tabs.len()
}

fn asks(store: &Store) -> bool {
    store.state().ui.confirm_dialog.is_some()
}

#[test]
fn quitting_with_unsaved_files_can_save_them_all_first() {
    let mut store = store_with_unsaved(&["a", "b"]);
    assert!(run(&mut store, Command::Quit).is_empty());
    assert!(asks(&store) && !store.state().ui.should_quit);

    let writes = choose(&mut store, "Save");
    assert_eq!(written(&writes), [path("a"), path("b")]);
    assert!(!store.state().ui.should_quit, "still writing");
    finish_writing(&mut store, writes, true);
    assert!(store.state().ui.should_quit);
}

#[test]
fn quitting_can_discard_or_be_cancelled() {
    let mut store = store_with_unsaved(&["a"]);
    run(&mut store, Command::Quit);
    let _ = store.dispatch(Action::ConfirmDialogCancel);
    assert!(!asks(&store) && !store.state().ui.should_quit);

    run(&mut store, Command::Quit);
    choose(&mut store, "Don't save");
    assert!(store.state().ui.should_quit);
}

#[test]
fn a_failed_save_keeps_everything_open() {
    let mut store = store_with_unsaved(&["a"]);
    run(&mut store, Command::Quit);
    let writes = choose(&mut store, "Save");
    finish_writing(&mut store, writes, false);
    assert!(!store.state().ui.should_quit);

    // 之后自己保存成功，也不会突然退出。
    let writes = run(&mut store, Command::Save);
    finish_writing(&mut store, writes, true);
    assert!(!store.state().ui.should_quit);
}

#[test]
fn edits_made_while_writing_are_asked_about_again() {
    let mut store = store_with_unsaved(&["a"]);
    run(&mut store, Command::CloseTab);
    let writes = choose(&mut store, "Save");
    run(&mut store, Command::InsertChar('y'));
    finish_writing(&mut store, writes, true);
    assert!(asks(&store));
    assert_eq!(open_tabs(&store), 1);
}

#[test]
fn closing_asks_only_when_there_is_something_to_lose() {
    let mut store = store_with_unsaved(&["a", "b"]);
    let writes = run(&mut store, Command::Save);
    finish_writing(&mut store, writes, true);
    run(&mut store, Command::CloseTab);
    assert_eq!((asks(&store), open_tabs(&store)), (false, 1));

    let _ = store.dispatch(Action::CloseTab { pane: 0, index: 0 });
    assert_eq!((asks(&store), open_tabs(&store)), (true, 1));
    choose(&mut store, "Don't save");
    assert_eq!(open_tabs(&store), 0);
}

#[test]
fn a_file_changed_by_another_program_is_not_overwritten_silently() {
    let mut store = store_with_unsaved(&["a"]);
    let changed = EditorAction::FileExternallyModified { path: path("a") };
    let _ = store.dispatch(Action::Editor(changed));

    assert!(run(&mut store, Command::Save).is_empty());
    let effects = choose(&mut store, "Reload, losing mine");
    assert!(matches!(effects.as_slice(), [Effect::ReloadFile(_)]));

    run(&mut store, Command::Save);
    let writes = choose(&mut store, "Overwrite");
    assert_eq!(written(&writes), [path("a")]);
}
