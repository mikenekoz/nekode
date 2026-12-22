use super::*;

fn insert(at: usize, text: &str) -> Vec<TextChange> {
    vec![TextChange {
        start: at,
        deleted: "".into(),
        inserted: text.into(),
    }]
}

#[test]
fn undo_reverses_the_changes_from_last_to_first() {
    let mut history = EditHistory::default();
    let changes = [insert(5, "b"), insert(0, "a")].concat();
    history.push(changes.clone(), vec![(0, 5)], vec![(0, 7), (0, 1)]);

    let undo = history.undo().unwrap();
    assert_eq!(undo.cursors, [(0, 5)]);
    assert_eq!(undo.changes, [changes[1].inverse(), changes[0].inverse()]);
    assert_eq!(history.undo(), None);

    let redo = history.redo().unwrap();
    assert_eq!(
        (redo.changes, redo.cursors),
        (changes, vec![(0, 7), (0, 1)])
    );
    assert_eq!(history.redo(), None);
}

#[test]
fn editing_after_an_undo_drops_what_was_undone() {
    let mut history = EditHistory::default();
    for text in ["a", "b"] {
        history.push(insert(0, text), vec![], vec![]);
    }
    history.undo();
    history.push(insert(0, "c"), vec![], vec![]);
    assert_eq!(history.redo(), None);
    assert_eq!(history.undo().unwrap().changes[0].deleted, "c");
    assert_eq!(history.undo().unwrap().changes[0].deleted, "a");
}

#[test]
fn it_is_dirty_unless_it_is_at_the_saved_revision() {
    let mut history = EditHistory::default();
    assert!(!history.is_dirty());
    history.push(insert(0, "a"), vec![], vec![]);
    let written = history.revision();
    history.push(insert(0, "b"), vec![], vec![]);
    history.mark_saved(written);
    assert!(history.is_dirty(), "edited while saving");
    history.undo();
    assert!(!history.is_dirty());
    history.undo();
    assert!(history.is_dirty());

    // 存过的那一步没有了，怎么撤销都回不到磁盘上的内容。
    history.push(insert(0, "c"), vec![], vec![]);
    history.undo();
    assert!(history.is_dirty());
}
