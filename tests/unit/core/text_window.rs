use super::*;

#[test]
fn window_handles_empty_and_zero_width() {
    assert_eq!(window("", 0, 0), (0, 0));
    assert_eq!(window("", 10, 0), (0, 0));

    let text = "abc";
    assert_eq!(window(text, 0, 0), (0, 0));
    assert_eq!(window(text, 2, 0), (2, 2));
    assert_eq!(window(text, 10, 0), (3, 3));
}

#[test]
fn window_ascii_keeps_cursor_visible() {
    let text = "abcdefghij";
    assert_eq!(window(text, 0, 5), (0, 5));
    assert_eq!(window(text, 3, 5), (0, 5));
    assert_eq!(window(text, 6, 5), (2, 7));
    assert_eq!(window(text, 10, 5), (5, 10));
}

#[test]
fn window_respects_char_boundaries_for_wide_chars() {
    let text = "你好世界";
    let (start, end) = window(text, text.len(), 4);
    assert_eq!((start, end), (6, 12));
    assert!(text.is_char_boundary(start));
    assert!(text.is_char_boundary(end));
    assert_eq!(&text[start..end], "世界");
}

#[test]
fn truncate_to_width_does_not_split_utf8() {
    let text = "éé";
    let end = truncate_to_width(text, 1);
    assert_eq!(end, "é".len());
    assert!(text.is_char_boundary(end));
    assert_eq!(&text[..end], "é");
}

#[test]
fn compute_window_start_with_combining_marks() {
    let text = "e\u{301}e\u{301}e\u{301}";
    let cursor = text.len();
    let start = compute_window_start(text, cursor, 1);
    assert!(text.is_char_boundary(start));
    let (s, e) = window(text, cursor, 1);
    assert!(text.is_char_boundary(s));
    assert!(text.is_char_boundary(e));
    assert!(s <= cursor && cursor <= text.len());
}

#[test]
fn wrap_breaks_at_spaces_when_it_can() {
    assert_eq!(wrap("save the file now", 9), ["save the", "file now"]);
    assert_eq!(wrap("abcdefgh ij", 4), ["abcd", "efgh", "ij"]);
    assert_eq!(wrap("中文没有空格", 5), ["中文", "没有", "空格"]);
    assert!(wrap("  ", 4).is_empty());
    assert!(
        wrap("中", 1).is_empty(),
        "a cell too narrow for the character"
    );
}

#[test]
fn cells_know_where_they_are() {
    let shown = |line, from| {
        let cells = cells(line, from, 4);
        let shown = cells.map(|cell| (cell.text, cell.index, cell.byte, cell.column, cell.width));
        shown.collect::<Vec<_>>()
    };
    let line = "a\t中e\u{301}!";
    let all = [
        ("a", 0, 0, 0, 1),
        ("\t", 1, 1, 1, 3),
        ("中", 2, 2, 4, 2),
        ("e\u{301}", 3, 5, 6, 1),
        ("!", 4, 8, 7, 1),
    ];
    assert_eq!(shown(line, 0), all);
    // 从中间开始时，露出一部分的也算。
    assert_eq!(shown(line, 2), all[1..]);
    assert_eq!(shown(line, 5), all[2..]);
    assert_eq!(shown(line, 6), all[3..]);
    assert_eq!(shown(line, 8), []);
    // 直接跳过普通字符时，后面跟着组合字符的不会拆开。
    assert_eq!(shown("xye\u{301}", 2), [("e\u{301}", 2, 2, 2, 1)]);
    assert_eq!(shown("xye\u{301}z", 3), [("z", 3, 5, 3, 1)]);
}

#[test]
fn columns_count_wide_characters_and_tabs() {
    let line = "a\t中e\u{301}!";
    let columns: Vec<u32> = (0..=6).map(|index| column_of(line, index, 4)).collect();
    assert_eq!(columns, [0, 1, 4, 6, 7, 8, 8]);
    assert_eq!(column_of("hello", 3, 4), 3);
    assert_eq!(column_of("hello", usize::MAX, 4), 5);
    assert_eq!(column_of("\t\t", usize::MAX, 8), 16);
}
