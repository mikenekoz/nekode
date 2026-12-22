use super::super::marked::{open, run, show};
use super::*;
use crate::core::edit::Motion;
use crate::kernel::services::ports::LspFoldingRange;

#[test]
fn moving() {
    use Command::*;
    let cases = [
        (Move(Motion::Left, 1), "a👍^b", "a^👍b"),
        (Move(Motion::Left, 1), "a\r\n^b", "a^\r\nb"),
        (Move(Motion::Right, 1), "a^\r\nb", "a\r\n^b"),
        (Move(Motion::Right, 1), "ab^", "ab^"),
        (Move(Motion::LineStart, 1), "a\nb^b", "a\n^bb"),
        (Move(Motion::LineEnd, 1), "a^中\r\nb", "a中^\r\nb"),
        (Move(Motion::FileStart, 1), "a\nb^", "^a\nb"),
        (Move(Motion::FileEnd, 1), "^a\nbb", "a\nbb^"),
        // 单词：标点和空白都跳过去，下划线算在单词里。
        (
            Move(Motion::WordLeft, 1),
            "let foo_bar();^",
            "let ^foo_bar();",
        ),
        (Move(Motion::WordLeft, 1), "let foo_^bar", "let ^foo_bar"),
        (Move(Motion::WordLeft, 1), "你好，世界^", "你好，^世界"),
        (Move(Motion::WordLeft, 1), "  ^", "^  "),
        (Move(Motion::WordLeft, 1), "ab\n^c", "ab^\nc"),
        (Move(Motion::WordRight, 1), "^foo_bar(); x", "foo_bar(); ^x"),
        (Move(Motion::WordRight, 1), "x ^= y", "x = ^y"),
        (Move(Motion::WordRight, 1), "a^\nb", "a\n^b"),
        // 有选区时按左右键停在那一头，别的方向从光标出发。
        (Move(Motion::Left, 1), "a~bc^d", "a^bcd"),
        (Move(Motion::Right, 1), "a^bc~d", "abc^d"),
        (Move(Motion::LineEnd, 1), "a~b^cd", "abcd^"),
        (ClearSelection, "a~b^cd", "ab^cd"),
        (Select(Motion::Right, 1), "a^bc", "a~b^c"),
        (Select(Motion::Left, 1), "a~bc^d", "a~b^cd"),
        (Select(Motion::Left, 1), "a~b^", "a^b"),
        (Select(Motion::Right, 1), "ab^", "ab^"),
        (Select(Motion::Up, 1), "abc\nab^", "ab^c\nab~"),
        (Select(Motion::WordLeft, 1), "foo bar^", "foo ^bar~"),
        (Select(Motion::LineStart, 1), "ab^c", "^ab~c"),
        (Select(Motion::LineEnd, 1), "a^bc", "a~bc^"),
        (SelectAll, "a^b\nc", "~ab\nc^"),
        (SelectWord, "foo b^ar", "foo ~bar^"),
        (SelectLine, "a\nb^b\r\nc", "a\n~bb^\r\nc"),
        // 每个光标各走各的，撞上了就并成一个。
        (Move(Motion::Left, 1), "^a^b c^d", "^ab ^cd"),
        (Select(Motion::Right, 1), "^a^bc", "~a~^b^c"),
        (RemoveSecondaryCursors, "^a^b", "^ab"),
    ];
    for (command, before, after) in cases {
        let mut tab = open("a.txt", before);
        let changed = run(&mut tab, command.clone());
        assert_eq!(show(&tab), after, "{command:?}: {before:?}");
        assert_eq!(changed, before != after, "{command:?}: {before:?}");
    }
}

#[test]
fn moving_up_and_down_remembers_the_column() {
    let mut tab = open("a.txt", "a long line^\nshort\ns");
    let mut go = |command, expected| {
        run(&mut tab, command);
        assert_eq!(tab.buffer.cursor(), expected);
    };
    go(Command::Move(Motion::Down, 1), (1, 5));
    go(Command::Move(Motion::Down, 1), (2, 1));
    go(Command::Move(Motion::Up, 1), (1, 5));
    go(Command::Move(Motion::Up, 1), (0, 11));
    // 左右移动之后从新的列算起。
    go(Command::Move(Motion::Down, 1), (1, 5));
    go(Command::Move(Motion::Left, 1), (1, 4));
    go(Command::Move(Motion::Up, 1), (0, 4));
}

#[test]
fn turning_pages_keeps_the_cursor_where_it_is_on_screen() {
    let mut tab = open("a.txt", &"long line\n".repeat(30));
    tab.viewport.height = 11;
    tab.buffer.set_cursor(3, 4);
    let mut go = |command, cursor, top| {
        run(&mut tab, command);
        assert_eq!(
            (tab.buffer.cursor(), tab.viewport.line_offset),
            (cursor, top)
        );
    };
    go(Command::Move(Motion::PageDown, 1), (13, 4), 10);
    go(Command::Move(Motion::PageDown, 1), (23, 4), 20);
    go(Command::Move(Motion::PageDown, 1), (30, 0), 30);
    go(Command::Move(Motion::PageUp, 1), (20, 4), 20);
    go(Command::Move(Motion::PageUp, 1), (10, 4), 10);
    go(Command::Move(Motion::PageUp, 1), (0, 4), 0);
}

#[test]
fn adding_cursors() {
    use Command::*;
    type Case<'a> = (&'a str, &'a [Command], &'a str, (usize, usize));
    // 最后一项是主光标的位置。
    let cases: &[Case] = &[
        ("a\n^b\nc", &[AddCursorAbove], "^a\n^b\nc", (0, 0)),
        (
            "a\n^b\nc",
            &[AddCursorAbove, AddCursorBelow],
            "^a\n^b\n^c",
            (1, 0),
        ),
        ("^a", &[AddCursorAbove], "^a", (0, 0)),
        ("f^oo", &[AddCursorAtNextMatch], "~foo^", (0, 3)),
        (
            "f^oo foo foo",
            &[AddCursorAtNextMatch, AddCursorAtNextMatch],
            "~foo^ ~foo^ foo",
            (0, 7),
        ),
        // 找到末尾再从头找，都选上之后就不动了。
        (
            "x ~x^ x",
            &[
                AddCursorAtNextMatch,
                AddCursorAtNextMatch,
                AddCursorAtNextMatch,
            ],
            "~x^ ~x^ ~x^",
            (0, 1),
        ),
        (
            "foo f^oo foo",
            &[AddCursorAtAllMatches],
            "~foo^ ~foo^ ~foo^",
            (0, 7),
        ),
        ("^", &[AddCursorAtAllMatches], "^", (0, 0)),
    ];
    for (before, commands, after, primary) in cases {
        let mut tab = open("a.txt", before);
        for command in *commands {
            run(&mut tab, command.clone());
        }
        assert_eq!(show(&tab), *after, "{before:?} {commands:?}");
        assert_eq!(tab.buffer.cursor(), *primary, "{before:?} {commands:?}");
    }
}

fn visible_lines(tab: &EditorTabState) -> Vec<usize> {
    let rows = tab.screen_rows(&tab.viewport);
    rows.iter().map(|row| row.line).collect()
}

#[test]
fn the_cursor_skips_folded_lines_and_unfolds_where_it_has_to_go() {
    let mut tab = open("a.txt", "0\n^1\n2\n3\n4");
    let fold = LspFoldingRange {
        start_line: 1,
        end_line: 3,
    };
    tab.set_folding_ranges_from_slice(0, &[fold]);
    run(&mut tab, Command::EditorFold);
    run(&mut tab, Command::Move(Motion::Down, 1));
    assert_eq!(tab.buffer.cursor(), (4, 0));
    run(&mut tab, Command::Move(Motion::Left, 1));
    assert_eq!(tab.buffer.cursor(), (1, 1));
    assert_eq!(visible_lines(&tab), [0, 1, 4]);

    tab.goto_byte_offset(4, 4);
    assert_eq!(tab.buffer.cursor(), (2, 0));
    assert_eq!(visible_lines(&tab), [0, 1, 2, 3, 4]);

    // 从里面折起来，光标移到第一行。
    run(&mut tab, Command::EditorFoldToggle);
    assert_eq!(tab.buffer.cursor(), (1, 0));
    run(&mut tab, Command::EditorFoldToggle);
    assert_eq!(visible_lines(&tab).len(), 5);
}

#[test]
fn going_to_an_offset_leaves_one_cursor_and_clamps() {
    let mut tab = open("a.txt", "~é^ ^x");
    tab.goto_byte_offset(99, 4);
    assert_eq!(show(&tab), "é x^");
}

#[test]
fn going_to_an_offset_scrolls_sideways_even_after_the_wheel() {
    let mut tab = open("a.txt", &format!("^{}", "x".repeat(200)));
    (tab.viewport.width, tab.viewport.height) = (20, 5);
    for (from, to) in [(0, 100), (50, 0)] {
        tab.viewport.horiz_offset = from;
        tab.viewport.follow_cursor = false;
        tab.goto_byte_offset(to, 4);
        let left = tab.viewport.horiz_offset as usize;
        assert!((left..left + 20).contains(&to), "{to}: {left}");
    }
}

