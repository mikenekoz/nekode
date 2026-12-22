use super::*;

#[test]
fn a_word_ends_where_the_kind_of_character_changes() {
    let cases = [
        ("hello_world foo", 5, (0, 11)),
        ("hello_world foo", 11, (11, 12)),
        ("let 变量名 = 1;", 4, (4, 7)),
        ("café", 0, (0, 4)),
        ("a::b", 2, (1, 3)),
        ("ab", 2, (2, 2)),
        ("ab", 9, (2, 2)),
    ];
    for (line, col, expected) in cases {
        assert_eq!(word_bounds_at(line, col), expected, "{line}: {col}");
    }
}

#[test]
fn line_breaks_are_not_part_of_a_word_or_line() {
    let rope = Rope::from_str("a \r\nb");
    let range = |granularity| Selection::from_pos((0, 1), granularity, &rope).range();
    assert_eq!(range(Granularity::Word), ((0, 1), (0, 2)));
    assert_eq!(range(Granularity::Line), ((0, 0), (0, 2)));
}
