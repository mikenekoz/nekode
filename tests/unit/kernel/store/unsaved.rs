use super::*;
use crate::core::edit::Motion;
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
    changed_by_another_program(&mut store, "a");

    assert!(run(&mut store, Command::Save).is_empty());
    let effects = choose(&mut store, "Reload, losing mine");
    assert!(matches!(effects.as_slice(), [Effect::ReloadFile(_)]));

    run(&mut store, Command::Save);
    let writes = choose(&mut store, "Overwrite");
    assert_eq!(written(&writes), [path("a")]);
}

fn changed_by_another_program(store: &mut Store, name: &str) {
    let changed = EditorAction::FileExternallyModified { path: path(name) };
    let _ = store.dispatch(Action::Editor(changed));
}

#[test]
fn every_file_changed_by_another_program_is_asked_about() {
    let mut store = store_with_unsaved(&["a", "b", "c"]);
    changed_by_another_program(&mut store, "a");
    changed_by_another_program(&mut store, "c");
    assert!(run(&mut store, Command::SaveAndQuit).is_empty());

    assert!(choose(&mut store, "Overwrite").is_empty());
    let message = &store.state().ui.confirm_dialog.as_ref().unwrap().message;
    assert!(message.starts_with("\"c\""), "{message}");
    let writes = choose(&mut store, "Overwrite");
    assert_eq!(written(&writes), [path("a"), path("b"), path("c")]);
    finish_writing(&mut store, writes, true);
    assert!(store.state().ui.should_quit);
}

#[test]
fn saving_and_quitting_works_with_nothing_to_save() {
    let mut store = store_with("a\n");
    run(&mut store, Command::SaveAndQuit);
    assert!(store.state().ui.should_quit);
}

#[test]
fn quitting_after_a_save_minds_everything_typed_meanwhile() {
    let mut store = store_with_unsaved(&["a", "b"]);
    let writes = run(&mut store, Command::Save);
    finish_writing(&mut store, writes, true);
    // 只有 a 要存；存的时候又在 b 里打字，还按了一次保存。
    run(&mut store, Command::Quit);
    let quitting = choose(&mut store, "Save");
    assert_eq!(written(&quitting), [path("a")]);
    run(&mut store, Command::InsertChar('y'));
    let saving = run(&mut store, Command::Save);
    run(&mut store, Command::InsertChar('z'));
    finish_writing(&mut store, quitting, true);
    assert!(!store.state().ui.should_quit, "still writing");
    finish_writing(&mut store, saving, true);
    assert!(asks(&store) && !store.state().ui.should_quit);
    choose(&mut store, "Don't save");
    assert!(store.state().ui.should_quit);
}

/// 打开内容是 `content` 的文件。
fn store_with(content: &str) -> Store {
    let mut store = store_with_unsaved(&[]);
    let _ = store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: path("a"),
        content: content.to_string(),
    }));
    store
}

fn text(store: &Store) -> String {
    store.state().active_tab().unwrap().buffer.text()
}

fn save(store: &mut Store) -> String {
    let effects = run(store, Command::Save);
    let written = effects.iter().find_map(|effect| match effect {
        Effect::WriteFile { rope, .. } => Some(rope.to_string()),
        _ => None,
    });
    finish_writing(store, effects, true);
    let tab = store.state().active_tab().unwrap();
    assert!(!tab.dirty);
    written.expect("written")
}

#[test]
fn saving_ends_the_file_with_one_newline() {
    for (content, saved) in [
        ("a", "a\n"),
        ("a\nb", "a\nb\n"),
        ("a\r\nb", "a\r\nb\r\n"),
        ("a\n", "a\n"),
        ("a\n\n", "a\n\n"),
        ("", ""),
    ] {
        let mut store = store_with(content);
        assert_eq!(save(&mut store), saved, "{content:?}");
        assert_eq!(text(&store), saved);
        assert_eq!(save(&mut store), saved, "saved again");
    }
}

#[test]
fn the_added_newline_moves_nothing_and_is_undone_with_the_last_edit() {
    let mut store = store_with("ab");
    run(&mut store, Command::Move(Motion::LineEnd, 1));
    run(&mut store, Command::InsertChar('c'));
    let cursor = |store: &Store| store.state().active_tab().unwrap().buffer.cursor();
    assert_eq!(save(&mut store), "abc\n");
    assert_eq!(cursor(&store), (0, 3));

    // 接着打字，不受影响。
    run(&mut store, Command::InsertChar('d'));
    assert_eq!(text(&store), "abcd\n");
    run(&mut store, Command::Undo);
    run(&mut store, Command::Undo);
    assert_eq!((text(&store), cursor(&store)), ("ab".into(), (0, 2)));
    run(&mut store, Command::Redo);
    assert_eq!(text(&store), "abc\n");
}

#[test]
fn every_file_saved_before_quitting_ends_with_a_newline() {
    let mut store = store_with_unsaved(&["a", "b"]);
    run(&mut store, Command::Quit);
    let texts: Vec<_> = choose(&mut store, "Save")
        .iter()
        .filter_map(|effect| match effect {
            Effect::WriteFile { rope, .. } => Some(rope.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["x\n", "x\n"]);
}

/// 写之前发现这个文件被别的程序改过。
fn refuse_writing(store: &mut Store, name: &str) {
    let path = path(name);
    let changed = EditorAction::FileExternallyModified { path: path.clone() };
    let _ = store.dispatch(Action::Editor(changed));
    let _ = store.dispatch(Action::SaveRefused(path));
}

#[test]
fn a_change_found_right_before_writing_is_asked_about() {
    let mut store = store_with_unsaved(&["a"]);
    let writes = run(&mut store, Command::Save);
    assert!(matches!(
        writes[..],
        [Effect::WriteFile {
            overwrite: false,
            ..
        }]
    ));
    refuse_writing(&mut store, "a");
    let writes = choose(&mut store, "Overwrite");
    assert!(matches!(
        writes[..],
        [Effect::WriteFile {
            overwrite: true,
            ..
        }]
    ));
    finish_writing(&mut store, writes, true);
    assert!(!asks(&store));
    assert!(store.unsaved_tabs(|_| true).is_empty());
}

#[test]
fn quitting_goes_on_after_every_refused_file_was_answered() {
    let mut store = store_with_unsaved(&["a", "b", "c"]);
    run(&mut store, Command::Quit);
    let mut writes = choose(&mut store, "Save");
    let last = writes.pop().unwrap();
    refuse_writing(&mut store, "a");
    refuse_writing(&mut store, "b");
    assert!(!asks(&store), "still writing");
    finish_writing(&mut store, vec![last], true);

    assert!(choose(&mut store, "Overwrite").is_empty());
    let writes = choose(&mut store, "Overwrite");
    assert_eq!(written(&writes), [path("a"), path("b")]);
    finish_writing(&mut store, writes, true);
    assert!(store.state().ui.should_quit);
}
