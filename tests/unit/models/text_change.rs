use super::*;

fn change(start: usize, deleted: &str, inserted: &str) -> TextChange {
    TextChange {
        start,
        deleted: deleted.into(),
        inserted: inserted.into(),
    }
}

#[test]
fn a_change_can_be_applied_and_taken_back() {
    let mut rope = Rope::from_str("你好 world");
    let change = change(1, "好 w", "们");
    change.apply(&mut rope);
    assert_eq!(rope, "你们orld");
    change.inverse().apply(&mut rope);
    assert_eq!(rope, "你好 world");
}

#[test]
fn offsets_follow_the_text_around_them() {
    // “bc” 换成 “XYZ”。
    let replaced = change(1, "bc", "XYZ");
    let moved: Vec<usize> = (0..=4).map(|offset| replaced.shift(offset)).collect();
    assert_eq!(moved, [0, 1, 2, 4, 5]);
    // 缩短时，里面的位置不会跑到后面的内容里去。
    assert_eq!(change(1, "bcd", "X").shift(3), 2);
    // 正好插在光标上，光标被推到后面。
    assert_eq!(change(1, "", "XY").shift(1), 3);
}

#[test]
fn replaying_shows_the_text_before_each_change() {
    let mut rope = Rope::from_str("abc");
    let changes = [
        change(2, "c", "CC"),
        change(0, "", "--"),
        change(3, "b", ""),
    ];
    changes.iter().for_each(|change| change.apply(&mut rope));
    assert_eq!(rope, "--aCC");

    let mut seen = Vec::new();
    replay(&rope, &changes, |rope, change| {
        seen.push(rope.slice(..change.start).to_string());
    });
    assert_eq!(seen, ["ab", "", "--a"]);
}
