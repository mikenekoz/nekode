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
        history.push(insert(0, text), vec![(0, 0)], vec![(0, 1)]);
    }
    history.undo();
    history.push(insert(0, "c"), vec![(0, 0)], vec![(0, 1)]);
    assert_eq!(history.redo(), None);
    assert_eq!(history.undo().unwrap().changes[0].deleted, "c");
    assert_eq!(history.undo().unwrap().changes[0].deleted, "a");
}

#[test]
fn an_amendment_belongs_to_the_last_unsaved_step() {
    let mut history = EditHistory::default();
    history.push(insert(0, "a"), vec![(0, 0)], vec![(0, 1)]);
    history.amend(insert(1, "\n"), vec![(0, 0)]);
    history.mark_saved(history.revision());
    history.amend(insert(0, "x"), vec![(0, 1)]);
    assert_eq!(history.undo().unwrap().changes.len(), 1, "after a save");
    assert!(!history.is_dirty());

    let undo = history.undo().unwrap();
    let deleted: Vec<_> = undo.changes.iter().map(|c| c.deleted.as_str()).collect();
    assert_eq!((deleted, undo.cursors), (vec!["\n", "a"], vec![(0, 0)]));
    assert_eq!(history.redo().unwrap().cursors, [(0, 1)]);
}

#[test]
fn it_is_dirty_unless_it_is_at_the_saved_revision() {
    let mut history = EditHistory::default();
    assert!(!history.is_dirty());
    history.push(insert(0, "a"), vec![(0, 0)], vec![(0, 1)]);
    let written = history.revision();
    history.push(insert(0, "b"), vec![(0, 0)], vec![(0, 1)]);
    history.mark_saved(written);
    assert!(history.is_dirty(), "edited while saving");
    history.undo();
    assert!(!history.is_dirty());
    history.undo();
    assert!(history.is_dirty());

    // 存过的那一步没有了，怎么撤销都回不到磁盘上的内容。
    history.push(insert(0, "c"), vec![(0, 0)], vec![(0, 1)]);
    history.undo();
    assert!(history.is_dirty());
}

/// 逐个输入 `text`，光标跟着走。
fn type_text(history: &mut EditHistory, start: usize, text: &str) {
    for (index, ch) in text.chars().enumerate() {
        let at = start + index;
        let after = vec![(0, at + 1)];
        history.push(insert(at, &ch.to_string()), vec![(0, at)], after);
    }
}

fn undone(history: &mut EditHistory) -> String {
    let step = history.undo().unwrap();
    let deleted = step.changes.iter().rev().map(|change| &*change.deleted);
    deleted.collect()
}

#[test]
fn typing_is_undone_word_by_word() {
    let mut history = EditHistory::default();
    type_text(&mut history, 0, "let  x = 你好");
    assert_eq!(undone(&mut history), "你好");
    assert_eq!(undone(&mut history), "= ");
    assert_eq!(history.redo().unwrap().cursors, [(0, 9)]);
    assert_eq!(undone(&mut history), "= ");
    assert_eq!(undone(&mut history), "x ");
    assert_eq!(undone(&mut history), "let  ");
    assert_eq!(history.undo(), None);
}

#[test]
fn moving_the_cursor_or_saving_starts_a_new_step() {
    let mut history = EditHistory::default();
    type_text(&mut history, 0, "ab");
    type_text(&mut history, 0, "cd");
    history.mark_saved(history.revision());
    type_text(&mut history, 2, "ef");
    assert_eq!(undone(&mut history), "ef");
    assert!(!history.is_dirty());
    assert_eq!(undone(&mut history), "cd");
    assert_eq!(undone(&mut history), "ab");
}
