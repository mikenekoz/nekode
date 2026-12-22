use super::super::{Action, EditorAction, Store};
use super::*;
use crate::core::edit::Motion;
use crate::core::Command;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::AppState;
use crate::models::FileTree;
use std::path::PathBuf;

const CODE: &str = "fn a() {\n    one();\n}\n";

fn store() -> Store {
    let root = PathBuf::from("/w");
    let tree = FileTree::new(root.clone());
    Store::new(AppState::new(root, tree, EditorConfig::default()))
}

fn open(store: &mut Store, name: &str) {
    store.dispatch(Action::Editor(EditorAction::OpenFile {
        pane: 0,
        path: store.state.workspace_root.join(name),
        content: CODE.to_string(),
    }));
}

fn run(store: &mut Store, command: Command) -> Vec<Effect> {
    store.dispatch(Action::RunCommand(command)).effects
}

fn note(store: &mut Store, action: NoteAction) {
    store.dispatch(Action::Note(action));
}

/// 在光标所在行写一条批注。
fn write(store: &mut Store, text: &str) {
    run(store, Command::AddNote);
    note(store, NoteAction::Input(text.to_string()));
    note(store, NoteAction::Save);
}

fn notice(store: &Store) -> &str {
    store
        .state
        .ui
        .notice
        .as_ref()
        .map_or("", |notice| &notice.text)
}

#[test]
fn a_note_is_written_saved_and_copied() {
    let mut store = store();
    run(&mut store, Command::AddNote);
    assert!(notice(&store).starts_with("Open a file"));

    open(&mut store, "src/a.rs");
    store.state.ui.focus = FocusTarget::Editor;
    run(&mut store, Command::AddNote);
    assert_eq!(store.state.ui.focus, FocusTarget::NoteBar);
    note(&mut store, NoteAction::Save);
    assert_eq!(notice(&store), "Write something first");
    assert!(run(&mut store, Command::CopyNotes).is_empty());
    assert!(notice(&store).contains("draft"));

    note(&mut store, NoteAction::Input("改名".to_string()));
    note(&mut store, NoteAction::Save);
    assert_eq!(store.state.ui.focus, FocusTarget::Editor);
    assert!(store.state.notes.writing().is_none());

    let effects = run(&mut store, Command::CopyNotes);
    let [Effect::SetClipboardText(text)] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let expected = "\n1. 改名\n\nsrc/a.rs:1\n```rust\nfn a() {\n```\n";
    assert!(text.ends_with(expected), "{text}");
    assert_eq!(notice(&store), "Copied 1 note");
    assert_eq!(store.state.notes.all().len(), 1, "copying keeps the notes");
}

#[test]
fn the_selection_is_what_gets_noted() {
    let mut store = store();
    open(&mut store, "a.rs");
    store.state.ui.focus = FocusTarget::Editor;
    run(&mut store, Command::SelectAll);
    run(&mut store, Command::AddNote);
    let places = &store.state.notes.all()[0].places;
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].rows, 0..3);
}

#[test]
fn marks_follow_edits_above_the_code() {
    let mut store = store();
    open(&mut store, "a.rs");
    run(&mut store, Command::Move(Motion::Down, 1));
    write(&mut store, "x");
    store.follow_notes();
    let marks = |store: &Store| {
        let tab = store.state.active_tab().unwrap();
        let marks = tab.note_marks.iter();
        let marks = marks.map(|mark| (mark.rows.clone(), mark.is_changed));
        marks.collect::<Vec<_>>()
    };
    assert_eq!(marks(&store), [(1..2, false)]);

    run(&mut store, Command::Move(Motion::Up, 1));
    run(&mut store, Command::InsertNewline);
    store.follow_notes();
    assert_eq!(marks(&store), [(2..3, false)]);

    run(&mut store, Command::Move(Motion::Down, 1));
    run(&mut store, Command::InsertChar('z'));
    store.follow_notes();
    assert_eq!(marks(&store), [(2..3, true)]);

    // 关掉文件批注还在，删掉批注标记也没了。
    run(&mut store, Command::ShowNotes);
    note(&mut store, NoteAction::DeleteSelected);
    store.follow_notes();
    assert_eq!(marks(&store), []);
}

#[test]
fn the_list_edits_deletes_and_jumps() {
    let mut store = store();
    open(&mut store, "a.rs");
    write(&mut store, "first");
    run(&mut store, Command::Move(Motion::Down, 1));
    write(&mut store, "second");

    run(&mut store, Command::ShowNotes);
    assert_eq!(store.state.ui.overlay.active, Some(OverlayKind::Notes));
    assert_eq!(store.state.notes.list.items().len(), 2);
    note(&mut store, NoteAction::EditSelected);
    assert_eq!(store.state.ui.overlay.active, None);
    assert_eq!(store.state.notes.writing().unwrap().0.text, "first");
    note(&mut store, NoteAction::Hide);
    assert_eq!(notice(&store), "", "a finished note is not a draft");

    let result = store.go_to_selected_note();
    assert!(matches!(
        result.effects.as_slice(),
        [.., Effect::CloseReview]
    ));
    assert_eq!(store.state.active_tab().unwrap().buffer.cursor().0, 0);

    run(&mut store, Command::ShowNotes);
    note(&mut store, NoteAction::DeleteSelected);
    assert_eq!(store.state.notes.all()[0].text, "second");

    note(&mut store, NoteAction::ClearAll);
    assert!(store.state.ui.confirm_dialog.is_some());
    assert_eq!(store.state.notes.all().len(), 1, "asks first");
    store.clear_notes();
    assert!(store.state.notes.is_empty());
}

#[test]
fn old_code_is_shown_in_the_review() {
    let mut store = store();
    let text = Rope::from_str(CODE);
    let place = Place::new("/w/a.rs".into(), Side::Before, &text, 1..2);
    note(&mut store, NoteAction::Add(vec![(place, text)]));
    note(&mut store, NoteAction::Input("x".to_string()));
    note(&mut store, NoteAction::Save);
    run(&mut store, Command::ShowNotes);
    let effects = store.go_to_selected_note().effects;
    assert!(matches!(
        effects.as_slice(),
        [Effect::ShowOldCode { path, row: 1 }] if path == Path::new("/w/a.rs")
    ));
}
