use super::*;

#[test]
fn columns_are_graphemes_and_offsets_are_chars() {
    // “é” 是两个字符，“👍🏽” 也是，换行符都不算在行里。
    let buffer = TextBuffer::from_text("ab\ne\u{301}👍🏽x\r\n");
    let len: Vec<usize> = (0..3).map(|row| buffer.line_grapheme_len(row)).collect();
    assert_eq!(len, [2, 3, 0]);
    let cases = [
        ((0, 0), 0),
        ((0, 2), 2),
        ((1, 0), 3),
        ((1, 1), 5),
        ((1, 2), 7),
        ((1, 3), 8),
        ((2, 0), 10),
    ];
    for (pos, offset) in cases {
        assert_eq!(buffer.pos_to_char(pos), offset, "{pos:?}");
        assert_eq!(buffer.char_to_pos(offset), pos, "{offset}");
    }
    // 列超出了落在行尾；字素和换行符中间的位置退到前面。
    assert_eq!(buffer.pos_to_char((1, 99)), 8);
    assert_eq!(buffer.pos_to_char((0, 99)), 2);
    assert_eq!(buffer.char_to_pos(4), (1, 0));
    assert_eq!(buffer.char_to_pos(9), (1, 3));
    assert_eq!(buffer.char_to_pos(99), (2, 0));
}

#[test]
fn only_newlines_start_a_new_line() {
    let buffer = TextBuffer::from_text("a\u{c}b\u{2028}c\rd\ne");
    assert_eq!(buffer.len_lines(), 2);
    assert_eq!(buffer.line(0), "a\u{c}b\u{2028}c\rd");
}

#[test]
fn an_empty_selection_has_no_text() {
    let mut buffer = TextBuffer::from_text("ab");
    buffer.set_selection(Some(Selection::between((0, 1), (0, 1))));
    assert!(!buffer.has_selection());
    assert_eq!(buffer.get_selection_text(), None);
    buffer.set_selection(Some(Selection::between((0, 2), (0, 1))));
    assert_eq!(buffer.get_selection_text().as_deref(), Some("b"));
}
