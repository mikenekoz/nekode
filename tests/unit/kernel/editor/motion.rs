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

#[test]
fn folds_move_with_the_lines_around_them() {
    let text = |lines: usize| "x\n".repeat(lines);
    let fold = |start_line, end_line| LspFoldingRange {
        start_line,
        end_line,
    };
    let hidden = |tab: &EditorTabState| {
        let rows = 0..tab.buffer.len_lines();
        let hidden: Vec<usize> = rows.filter(|row| tab.is_folded_away(*row)).collect();
        hidden.first().copied().zip(hidden.last().copied())
    };
    // 折起第 10 到 20 行，在别处改一下，看现在藏着哪几行。
    let after = |start: (usize, usize), end: (usize, usize), inserted: &str| {
        let mut tab = open("a.txt", &format!("^{}", text(30)));
        tab.set_folding_ranges_from_slice(0, &[fold(2, 4), fold(10, 20)]);
        tab.goto_byte_offset(20, 4);
        run(&mut tab, Command::EditorFold);
        assert_eq!(hidden(&tab), Some((11, 20)));
        let at = |pos| tab.buffer.pos_to_char(pos);
        let edit = (at(start)..at(end), inserted.to_string());
        tab.replace_ranges(vec![edit], 4);
        (hidden(&tab), tab)
    };
    let (rows, mut tab) = after((4, 1), (4, 1), "\n");
    assert_eq!(rows, Some((12, 21)));
    // 服务器的答复到了，还是折着的。
    tab.set_folding_ranges_from_slice(1, &[fold(2, 5), fold(11, 21)]);
    assert_eq!(hidden(&tab), Some((12, 21)));
    run(&mut tab, Command::Undo);
    assert_eq!(hidden(&tab), Some((11, 20)));

    let cases = [
        // 在开头那一行的行首、行尾，和最后一行后面。
        ((10, 0), (10, 0), "a\n", Some((12, 21))),
        ((20, 1), (20, 1), "\na", Some((11, 20))),
        // 整行删掉上面的，和接到上一行后面。
        ((3, 0), (5, 0), "", Some((9, 18))),
        ((9, 1), (10, 0), "", Some((10, 19))),
        ((9, 0), (10, 0), "a\nb\n", Some((12, 21))),
        // 改的地方不多不少，行没动。
        ((10, 0), (10, 1), "yy", Some((11, 20))),
        // 开头或结尾删掉了，就不折了。
        ((10, 0), (11, 0), "", None),
        ((19, 1), (21, 0), "", None),
    ];
    for (start, end, inserted, expected) in cases {
        let (rows, _) = after(start, end, inserted);
        assert_eq!(rows, expected, "{start:?}..{end:?} {inserted:?}");
    }

    // 在开头那一行后面回车，光标不能藏进去。
    let (_, mut tab) = after((0, 0), (0, 0), "");
    tab.goto_byte_offset(21, 4);
    run(&mut tab, Command::EditorFold);
    run(&mut tab, Command::InsertNewline);
    assert_eq!(tab.buffer.cursor().0, 11);
    assert_eq!(hidden(&tab), None);
}

#[test]
fn folded_lines_do_not_count_as_apart() {
    let mut tab = open("a.txt", &format!("^{}", "x\n".repeat(30)));
    let folds = [(2, 4), (10, 20), (12, 15), (25, 27)];
    let folds = folds.map(|(start_line, end_line)| LspFoldingRange {
        start_line,
        end_line,
    });
    tab.set_folding_ranges_from_slice(0, &folds);
    assert_eq!(tab.rows_apart(5, 1), 4);
    for row in [2, 10, 25] {
        tab.goto_byte_offset(row * 2, 4);
        run(&mut tab, Command::EditorFold);
    }
    assert_eq!((tab.rows_apart(1, 9), tab.rows_apart(22, 9)), (6, 3));
    for from in 0..30 {
        for to in from..30 {
            let shown = (from + 1..=to).filter(|row| !tab.is_folded_away(*row));
            let shown = shown.count();
            assert_eq!(
                [tab.rows_apart(from, to), tab.rows_apart(to, from)],
                [shown; 2]
            );
        }
    }
}
