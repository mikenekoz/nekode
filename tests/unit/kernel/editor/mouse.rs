use super::super::marked::{open, show};
use super::*;

/// 按下、拖到最后一处、松开之后的样子。
fn drag(text: &str, granularity: Granularity, path: &[Pos]) -> String {
    let mut tab = open("a.txt", text);
    let (start, rest) = path.split_first().unwrap();
    tab.place_cursor(start.0, start.1, granularity, 4);
    for (row, col) in rest {
        tab.extend_selection(*row, *col, 4);
    }
    tab.end_selection_gesture();
    show(&tab)
}

#[test]
fn clicking_and_dragging() {
    use Granularity::*;
    let text = "one two three\nfour\nfive";
    let cases: &[(Granularity, &[Pos], &str)] = &[
        (Char, &[(0, 1)], "o^ne two three\nfour\nfive"),
        (Char, &[(0, 1), (0, 5)], "o~ne t^wo three\nfour\nfive"),
        (Char, &[(0, 5), (0, 1)], "o^ne t~wo three\nfour\nfive"),
        (Word, &[(0, 5)], "one ~two^ three\nfour\nfive"),
        // 按单词、按行拖动时，经过的整个选上，一开始点的那个始终选着。
        (Word, &[(0, 5), (0, 9)], "one ~two three^\nfour\nfive"),
        (Word, &[(0, 5), (0, 1)], "^one two~ three\nfour\nfive"),
        (
            Word,
            &[(0, 5), (0, 1), (0, 5)],
            "one ~two^ three\nfour\nfive",
        ),
        (Line, &[(1, 2)], "one two three\n~four^\nfive"),
        (Line, &[(1, 2), (2, 1)], "one two three\n~four\nfive^"),
        (Line, &[(1, 2), (0, 9)], "^one two three\nfour~\nfive"),
    ];
    for (granularity, path, expected) in cases {
        let shown = drag(text, *granularity, path);
        assert_eq!(shown, *expected, "{granularity:?} {path:?}");
    }
}

#[test]
fn adding_a_cursor_makes_it_the_primary_one() {
    let mut tab = open("a.txt", "a^bc\ndef\n");
    assert!(tab.add_cursor_at(1, 2, 4));
    assert_eq!(show(&tab), "a^bc\nde^f\n");
    assert_eq!(tab.buffer.cursor(), (1, 2));
    assert!(!tab.add_cursor_at(1, 2, 4), "there is one already");
    // 普通单击又回到一个光标。
    tab.place_cursor(0, 0, Granularity::Char, 4);
    assert_eq!(show(&tab), "^abc\ndef\n");
}
