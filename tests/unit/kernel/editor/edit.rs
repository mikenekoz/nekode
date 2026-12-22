use super::super::marked::{open, run, show, type_keys};
use super::*;
use crate::core::edit::Motion;
use crate::models::{Granularity, Selection};
use ropey::Rope;

#[test]
fn typing() {
    let cases = [
        // 括号和引号成对输入，再打一次右边那个就跳过去。
        ("a.rs", "^", "()", "()^"),
        ("a.rs", "^", "\"\"", "\"\"^"),
        ("a.rs", "^", "''", "''^"),
        ("a.py", "^", "(", "(^)"),
        ("a.txt", "^", "(", "(^"),
        ("a.txt", "(a^)", ")", "(a)^)"),
        ("a.txt", "say ^\"", "\"", "say \"^\""),
        // 在空括号里回车，右括号另起一行；中间只有空白也算空的。
        ("a.rs", "fn main() ^", "{\n", "fn main() {\n    ^\n}"),
        ("a.rs", "fn main() ^", "{  \n", "fn main() {\n    ^\n}"),
        ("a.rs", "\tvec![^];", "\n", "\tvec![\n\t\t^\n\t];"),
        ("a.go", "import (^)", "\n", "import (\n\t^\n)"),
        // 缩进单位随语言变。
        ("a.cpp", "int main() ^", "{\n", "int main() {\n\t^\n}"),
        ("a.rs", "^", "\t", "    ^"),
        ("a.go", "^", "\t", "\t^"),
        // 补到下一级的位置：一个汉字占两列。
        ("a.rs", "中^abc", "\t", "中  ^abc"),
        // 新的一行沿用缩进，冒号之后更深一级。
        ("a.py", "\tx = 1^", "\n", "\tx = 1\n\t^"),
        ("a.py", "if value:  ^", "\n", "if value:  \n    ^"),
        // 换行符和文件里原有的一致。
        ("a.rs", "x\r\n{^}", "\n", "x\r\n{\r\n    ^\r\n}"),
        // 注释里不补括号，下一行又恢复。
        ("a.rs", "/// f^", "({\n(", "/// f({\n(^)"),
        // 选中的内容被换掉；能成对的就包起来，还选着它。
        ("a.rs", "a ~b^ c", "x", "a x^ c"),
        ("a.rs", "a ~b^ c", "(", "a (~b^) c"),
        ("a.rs", "a ^b~ c", "\"x", "a \"x^\" c"),
        ("a.txt", "a ~b^ c", "(", "a (^ c"),
        ("a.rs", "{~x^}", "\n", "{\n    ^\n}"),
        // 组合字符和前一个字符合成一个字素。
        ("a.txt", "e^x", "\u{301}y", "e\u{301}y^x"),
        ("a.txt", "e^", "\u{301}\u{8}", "^"),
        // 每个光标都输入，同一行的也各自挪开。
        ("a.txt", "a^bcd^ef\n^", "X", "aX^bcdX^ef\nX^"),
        ("a.rs", "f^ g^", "()", "f()^ g()^"),
        ("a.rs", "{^}\n{^}", "\n", "{\n    ^\n}\n{\n    ^\n}"),
    ];
    for (path, before, keys, after) in cases {
        let mut tab = open(path, before);
        type_keys(&mut tab, keys);
        assert_eq!(show(&tab), after, "{path}: {before:?} + {keys:?}");
        while run(&mut tab, Command::Undo) {}
        assert_eq!(tab.buffer.text(), open(path, before).buffer.text());
    }
}

#[test]
fn tab_steps_over_one_closing_mark_at_a_time() {
    let cases = [
        ("a.c", "printf(\"hi^\")", "\t", "printf(\"hi\"^)"),
        ("a.cu", "printf(\"hi^\")", "\t\t;", "printf(\"hi\");^"),
        ("a.py", "f(g(x^))", "\t, y", "f(g(x), y^)"),
        ("a.rs", "let a = ['x^'];", "\t\t", "let a = ['x']^;"),
        ("a.cpp", "f(\"^\")", "\t", "f(\"\"^)"),
        ("a.py", "f\"{a['b^']}\"", "\t\t\t\t", "f\"{a['b']}\"^"),
        ("a.c", "f(a^) g(b^)", "\t", "f(a)^ g(b)^"),
        // 左引号、行首的缩进和不会自动补括号的文件，照常缩进。
        ("a.py", "a = ^\"x\"", "\t", "a =     ^\"x\""),
        ("a.py", "a = f^\"x\"", "\t", "a = f   ^\"x\""),
        ("a.c", "f(\n\t^)", "\t", "f(\n\t\t^)"),
        ("a.c", "f(a^, b)", "\t", "f(a\t^, b)"),
        ("a.txt", "(a^)", "\t", "(a\t^)"),
        // 选中了内容是整行缩进。
        ("a.c", "f(~a^)", "\t", "\tf(~a^)"),
    ];
    for (path, before, keys, after) in cases {
        let mut tab = open(path, before);
        type_keys(&mut tab, keys);
        assert_eq!(show(&tab), after, "{path}: {before:?} + {keys:?}");
    }
}

#[test]
fn deleting() {
    let cases = [
        (Command::DELETE_BACKWARD, "a👍🏽^b", "a^b"),
        (Command::DELETE_BACKWARD, "a\n^b", "a^b"),
        (Command::DELETE_BACKWARD, "中\r\n^b", "中^b"),
        (Command::DELETE_BACKWARD, "^ab", "^ab"),
        (Command::DELETE_BACKWARD, "a~bc^d", "a^d"),
        (Command::DELETE_BACKWARD, "a^b^c\n^", "^c^"),
        (Command::DELETE_FORWARD, "^e\u{301}b", "^b"),
        (Command::DELETE_FORWARD, "a^\r\nb", "a^b"),
        (Command::DELETE_FORWARD, "ab^", "ab^"),
        (Command::DELETE_SELECTION, "ab^", "ab^"),
        (Command::DELETE_SELECTION, "~ab^ ~cd^", "^ ^"),
        (Command::DELETE_TO_LINE_END, "a^bc\nd", "a^\nd"),
        (Command::DELETE_TO_LINE_END, "a^\r\nd", "a^d"),
        (Command::DELETE_TO_LINE_END, "a^b^c\nd", "a^\nd"),
        (Command::DELETE_LINE, "a\nb^b\nc", "a\n^c"),
        (Command::DELETE_LINE, "a\nb^b", "a\n^"),
        (Command::DELETE_LINE, "~a^b\nc", "^b\nc"),
        // 同一行上有两个光标，也只删这一行。
        (Command::DELETE_LINE, "a\nb^b^\nc\n^d", "a\n^c\n^"),
        // 一个删选区，一个删紧挨着的字符。
        (Command::DELETE_BACKWARD, "~ab^c^d", "^d"),
    ];
    for (command, before, after) in cases {
        let mut tab = open("a.txt", before);
        let changed = run(&mut tab, command.clone());
        assert_eq!(show(&tab), after, "{command:?}: {before:?}");
        assert_eq!(changed, before != after, "{command:?}: {before:?}");
    }
}

#[test]
fn undo_and_redo_put_every_cursor_back() {
    let mut tab = open("a.txt", "~a^bc\n~a^bc");
    type_keys(&mut tab, "XY");
    assert_eq!(show(&tab), "XY^bc\nXY^bc");

    // 先换掉选中的内容，再接着输入，是两步。
    let mut undo = |expected: &str| {
        assert!(run(&mut tab, Command::Undo));
        assert_eq!(show(&tab), expected);
    };
    undo("X^bc\nX^bc");
    undo("a^bc\na^bc");
    assert!(!run(&mut tab, Command::Undo));
    assert!(!tab.dirty);

    // 移走光标不影响重做；重做之后光标回到编辑的地方。
    run(&mut tab, Command::RemoveSecondaryCursors);
    assert!(run(&mut tab, Command::Redo));
    assert_eq!(show(&tab), "X^bc\nX^bc");

    // 撤销之后又输入，被撤销的那些就不能重做了。
    run(&mut tab, Command::Undo);
    type_keys(&mut tab, "Z");
    assert!(!run(&mut tab, Command::Redo));
}

#[test]
fn copying_and_cutting_take_every_selection_in_order() {
    let mut tab = open("a.txt", "~foo^ bar ~baz^");
    // 主光标在后面也一样按先后排。
    let mut cursors = tab.cursors();
    cursors.reverse();
    tab.set_cursors(cursors);
    let config = EditorConfig::default();
    let copied = |effects: Vec<Effect>| match effects.as_slice() {
        [Effect::SetClipboardText(text)] => text.clone(),
        other => panic!("unexpected {other:?}"),
    };

    let (changed, effects) = tab.apply_command(Command::Copy, 0, &config);
    assert_eq!((changed, copied(effects).as_str()), (false, "foo\nbaz"));
    let (changed, effects) = tab.apply_command(Command::Cut, 0, &config);
    assert_eq!((changed, copied(effects).as_str()), (true, "foo\nbaz"));
    assert_eq!(show(&tab), "^ bar ^");
    run(&mut tab, Command::Undo);
    assert_eq!(tab.buffer.text(), "foo bar baz");

    let mut tab = open("a.txt", "^foo");
    let (changed, effects) = tab.apply_command(Command::Cut, 0, &config);
    assert!(!changed && effects.is_empty(), "nothing is selected");
}

#[test]
fn pasting() {
    let cases = [
        ("a~b^c", "X", "aX^c"),
        ("a^", "1\n2", "a1\n2^"),
        // 行数和光标数一样，一个光标分一行；否则每个光标都粘贴全部。
        ("^a\n^b\n~c^", "1\r\n2\n3", "1^a\n2^b\n3^"),
        ("^a\n^b", "1\n", "1\n^a\n1\n^b"),
        ("^a\n^b", "x", "x^a\nx^b"),
        ("a\r\n^", "1\n2\r\n", "a\r\n1\r\n2\r\n^"),
    ];
    for (before, text, after) in cases {
        let mut tab = open("a.txt", before);
        assert!(tab.insert_text(text, 4));
        assert_eq!(show(&tab), after, "{before:?} + {text:?}");
        assert!(run(&mut tab, Command::Undo));
        assert_eq!(tab.buffer.text(), open("a.txt", before).buffer.text());
    }
}

#[test]
fn replacing_ranges_keeps_cursors_with_their_text() {
    let replace = |marked: &str, edits: &[(Range<usize>, &str)]| {
        let mut tab = open("a.txt", marked);
        let edits = edits
            .iter()
            .map(|(range, text)| (range.clone(), text.to_string()));
        let changed = tab.replace_ranges(edits.collect(), 4);
        (tab, changed)
    };
    type Case<'a> = (&'a str, &'a [(Range<usize>, &'a str)], &'a str);
    let cases: &[Case] = &[
        ("^abcdef", &[(4..6, "XY")], "^abcdXY"),
        ("abcd^ef", &[(0..2, "XYZ")], "XYZcd^ef"),
        ("a^bcdef", &[(0..2, "XYZ")], "X^YZcdef"),
        ("abc^def", &[(0..6, "x")], "x^"),
        ("^abc", &[(0..3, "x")], "^x"),
        ("a^bc", &[(1..1, "XYZ")], "aXYZ^bc"),
        ("a~b^c ^d", &[(0..0, "++"), (2..4, "")], "++a~b^^d"),
        ("e\u{301}xy^", &[(2..4, "z\u{301}q")], "e\u{301}z\u{301}q^"),
    ];
    for (before, edits, after) in cases {
        let (mut tab, changed) = replace(before, edits);
        assert!(changed);
        assert_eq!(show(&tab), *after, "{before:?} {edits:?}");
        assert!(run(&mut tab, Command::Undo), "one undo step");
        assert!(!run(&mut tab, Command::Undo), "one undo step");
    }
    let (tab, changed) = replace("ab^", &[(0..1, "a"), (2..2, "")]);
    assert!(!changed && !tab.dirty, "nothing changes");
}

#[test]
fn a_line_comment_goes_on_at_its_end_but_a_block_comment_does_not() {
    // 光标都在第一行末尾。
    let cases = [
        ("a.rs", "// see", true),
        ("a.rs", "// see\nlet x;", true),
        ("a.rs", "/// see\nfn f() {}", true),
        ("a.py", "x = 1  # see", true),
        ("a.go", "//", true),
        ("a.rs", "/* see */", false),
        ("a.rs", "/* see\n*/", true),
        ("a.css", "/**/", false),
        ("a.html", "<!-- see -->", false),
        ("a.rs", "let s = \"see\"", false),
        ("a.txt", "// see", false),
    ];
    for (path, text, expected) in cases {
        let tab = open(path, text);
        let end = tab.buffer.pos_to_char((0, tab.buffer.line_grapheme_len(0)));
        let writes_comment = tab.writes_string_or_comment_at_char(end);
        assert_eq!(writes_comment, expected, "{path}: {text}");
    }
}

/// 随便编辑一通：光标始终有效，每次的增量都对得上，全部撤销再重做能回到同样的地方。
#[test]
fn random_editing_can_be_replayed_and_undone() {
    let commands = [
        Command::InsertNewline,
        Command::InsertTab,
        Command::DELETE_BACKWARD,
        Command::DELETE_FORWARD,
        Command::DELETE_LINE,
        Command::DELETE_TO_LINE_END,
        Command::Move(Motion::Left, 1),
        Command::Move(Motion::Right, 1),
        Command::Move(Motion::Up, 1),
        Command::Move(Motion::Down, 1),
        Command::Move(Motion::WordLeft, 1),
        Command::Select(Motion::Left, 1),
        Command::Select(Motion::Down, 1),
        Command::Select(Motion::WordRight, 1),
        Command::AddCursorAbove,
        Command::AddCursorBelow,
        Command::AddCursorAtNextMatch,
        Command::RemoveSecondaryCursors,
        Command::Undo,
        Command::Undo,
        Command::Redo,
        Command::MoveLineDown,
        Command::TOGGLE_COMMENT,
    ];
    let typed = [
        'a', 'b', ' ', '_', '.', '(', ')', '{', '"', 'é', '你', '\u{301}', '👍', '🏽',
    ];
    let mut seed = 0xC0FFEE_u64;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) as usize % limit
    };

    let text = "fn a() {\r\n\tlet b = 1;\r\n}\r\n";
    let plain = |tab: &EditorTabState| tab.buffer.text();
    for path in ["a.rs", "a.css"] {
        let mut tab = open(path, &format!("^{text}"));
        let mut mirror: Rope = tab.buffer.rope().clone();
        for step in 0..2000 {
            let command = match random(2) {
                0 => Command::InsertChar(typed[random(typed.len())]),
                _ => commands[random(commands.len())].clone(),
            };
            let version = tab.edit_version;
            run(&mut tab, command.clone());
            if tab.edit_version != version {
                tab.last_changes.iter().for_each(|c| c.apply(&mut mirror));
            }
            let context = format!("{path} step {step}: {command:?}");
            assert_eq!(&mirror, tab.buffer.rope(), "{context}");
            let anchors = tab.selections().map(Selection::anchor);
            for (row, col) in tab.positions().chain(anchors) {
                assert!(row < tab.buffer.len_lines(), "{context}");
                assert!(col <= tab.buffer.line_grapheme_len(row), "{context}");
            }
        }

        while run(&mut tab, Command::Redo) {}
        let edited = plain(&tab);
        while run(&mut tab, Command::Undo) {}
        assert_eq!(plain(&tab), text);
        while run(&mut tab, Command::Redo) {}
        assert_eq!(plain(&tab), edited);
    }
}

#[test]
fn an_empty_selection_from_a_click_is_not_replaced_by_text() {
    let mut tab = open("a.txt", "^ab");
    tab.place_cursor(0, 1, Granularity::Char, 4);
    assert!(tab.buffer.selection().is_some_and(Selection::is_empty));
    type_keys(&mut tab, "x");
    assert_eq!(show(&tab), "ax^b");
}
