use super::*;
use crate::kernel::notes::NoteAction;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::{Action, AppState, Store};
use crate::models::FileTree;
use ropey::Rope;
use std::path::PathBuf;

/// 写着 `text` 的一条批注，指着 `places` 处代码。
fn written(text: &str, places: usize) -> Store {
    let root = PathBuf::from("/w");
    let tree = FileTree::new(root.clone());
    let mut store = Store::new(AppState::new(root, tree, EditorConfig::default()));
    let code = Rope::from_str(&"x\n".repeat(places));
    let place = |row| {
        let place = Place::new("/w/a.rs".into(), Side::Now, &code, row..row + 1);
        (place, code.clone())
    };
    let places = (0..places).map(place).collect();
    store.dispatch(Action::Note(NoteAction::Add(places)));
    store.dispatch(Action::Note(NoteAction::DeleteToStart));
    store.dispatch(Action::Note(NoteAction::Input(text.to_string())));
    store
}

fn layout(store: &Store, width: u16, height: u16) -> NoteBarLayout {
    let (note, writing) = store.state().notes.writing().unwrap();
    NoteBarLayout::new(Rect::new(0, 0, width, height), note, writing)
}

fn lines(text: &str, width: u16) -> Vec<&str> {
    wrap(text, width)
        .into_iter()
        .map(|line| &text[line])
        .collect()
}

#[test]
fn text_wraps_without_losing_anything() {
    assert_eq!(lines("", 10), [""]);
    assert_eq!(lines("one two three", 9), ["one two ", "three"]);
    assert_eq!(lines("abcdefgh", 5), ["abcd", "efgh"]);
    // 中文占两格，哪里都能断。
    assert_eq!(lines("照这样写回来", 7), ["照这样", "写回来"]);
    assert_eq!(lines("ab 照样", 1).concat(), "ab 照样");
}

#[test]
fn the_caret_and_clicks_agree_on_every_character() {
    let text = "丢了 [1] 的检查 keep the check here";
    let store = written(text, 1);
    let (note, _) = store.state().notes.writing().unwrap();
    for width in [12, 20, 80] {
        let layout = layout(&store, width, NoteBarLayout::height(note, width));
        for (at, _) in text.char_indices() {
            let caret = layout.caret(note, at).unwrap();
            assert_eq!(layout.cursor_at(note, caret), Some(at), "{width} {at}");
        }
    }
}

#[test]
fn up_and_down_keep_the_column() {
    let store = written("one two three", 1);
    let (note, _) = store.state().notes.writing().unwrap();
    let layout = layout(&store, 12, 5);
    assert_eq!(layout.step_line(note, 2, true), Some(10));
    assert_eq!(layout.step_line(note, 10, false), Some(2));
    assert_eq!(layout.step_line(note, 2, false), None);
    assert_eq!(layout.step_line(note, 10, true), None);
}

#[test]
fn a_small_bar_still_shows_the_line_being_written() {
    let store = written(&"word ".repeat(40), 6);
    let (note, writing) = store.state().notes.writing().unwrap();
    for height in 3..14 {
        let layout = layout(&store, 20, height);
        assert!(layout.caret(note, writing.cursor).is_some(), "{height}");
    }
    let tall = layout(&store, 20, NoteBarLayout::height(note, 20));
    let shown: Vec<_> = tall.places.iter().map(|(_, index, _)| *index).collect();
    assert_eq!(shown, [2, 3, 4, 5]);
}

#[test]
fn nothing_panics_however_small_the_bar_is() {
    let store = written("照 [2] 的写法", 3);
    let (note, writing) = store.state().notes.writing().unwrap();
    let theme = Theme::default();
    for (width, height) in (0..8).flat_map(|w| (0..6).map(move |h| (w, h))) {
        let layout = layout(&store, width, height);
        let view = NoteBarPainter {
            note,
            writing,
            is_focused: true,
            files: vec!["a.rs".to_string(); 3],
            hint: "Enter save".to_string(),
            theme: &theme,
        };
        view.paint(&mut Painter::new(), &layout);
    }
}

#[test]
fn labels_say_which_side_and_whether_it_changed() {
    let text = Rope::from_str("a\nb\nc\n");
    let mut place = Place::new("a.rs".into(), Side::Before, &text, 0..2);
    assert_eq!(place_label(&place, "src/a.rs"), "src/a.rs:1-2 (before)");
    place.side = Side::Now;
    assert_eq!(place_label(&place, "src/a.rs"), "src/a.rs:1-2");
    place.is_changed = true;
    assert_eq!(place_label(&place, "src/a.rs"), "src/a.rs:1-2 (changed)");
}
