use super::*;

#[test]
fn edits_and_moves_by_whole_characters() {
    let mut text = String::from("a中");
    let mut cursor = text.len();

    assert!(move_left(&text, &mut cursor));
    assert_eq!(cursor, 1);
    insert(&mut text, &mut cursor, '😀');
    assert_eq!((text.as_str(), cursor), ("a😀中", 5));
    assert!(move_right(&text, &mut cursor));
    assert!(!move_right(&text, &mut cursor));
    assert!(backspace(&mut text, &mut cursor));
    assert!(backspace(&mut text, &mut cursor));
    assert_eq!((text.as_str(), cursor), ("a", 1));
}

#[test]
fn does_nothing_at_the_start() {
    let mut text = String::from("a");
    let mut cursor = 0;
    assert!(!backspace(&mut text, &mut cursor));
    assert!(!move_left(&text, &mut cursor));
    assert_eq!(text, "a");
}
