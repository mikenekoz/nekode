use super::super::marked::{open, show, type_keys};
use super::used_in;
use crate::kernel::language::IndentUnit::{self, Spaces, Tabs};
use ropey::Rope;

#[test]
fn the_indent_is_read_from_the_text() {
    let cases: &[(&str, Option<IndentUnit>)] = &[
        ("", None),
        ("a\nb\n", None),
        ("def a():\n    b\n    if c:\n        d\n", Some(Spaces(4))),
        ("a:\n  b:\n    c: 1\n", Some(Spaces(2))),
        ("a {\n\tb {\n\t\tc\n", Some(Tabs(1))),
        ("a {\n\t\tb {\n\t\t\t\tc\n", Some(Tabs(2))),
        // Tab 后面再用空格对齐，仍然算 Tab。
        ("a(\n\tb,\n\t  c\n", Some(Tabs(1))),
        // 块注释里的星号、空行、为了对齐而多出来的空格都不算一级。
        ("/*\n * a\n */\n", None),
        ("f(a,\n  \n            b)\nif c:\n    d\n", Some(Spaces(4))),
        // 混用时跟多的一边。
        ("a\n\tb\nc\n    d\ne\n    f\n", Some(Spaces(4))),
    ];
    for (text, expected) in cases {
        assert_eq!(used_in(&Rope::from_str(text)), *expected, "{text:?}");
    }
}

#[test]
fn typing_follows_the_indent_of_the_file() {
    let cases = [
        // 空文件看语言。
        ("a.py", "^", "\t", "    ^"),
        ("a.rs", "^", "\t", "    ^"),
        ("a.c", "^", "\t", "\t^"),
        ("a.cu", "^", "\t", "\t^"),
        ("a.yaml", "a:^", "\n\t", "a:\n  ^"),
        // 回车多缩进一级，Tab 补到下一级的位置。
        (
            "a.py",
            "if a:\n    if b:^",
            "\nc",
            "if a:\n    if b:\n        c^",
        ),
        ("a.rs", "a\n    b\n  ^c", "\t", "a\n    b\n    ^c"),
        ("a.rs", "a\n    b\n中^", "\t", "a\n    b\n中  ^"),
        ("a.rs", "a\n\tb\n^", "\t", "a\n\tb\n\t^"),
        ("a.c", "a {\n\t\tb\n^", "\t", "a {\n\t\tb\n\t\t^"),
        ("a.rs", "a\n    b {^}", "\n", "a\n    b {\n        ^\n    }"),
        // 退格在缩进里一次退一级，在文字中间只删一个。
        ("a.rs", "a\n        ^b", "\u{8}", "a\n^b"),
        ("a.rs", "a\n    b\n        ^c", "\u{8}", "a\n    b\n    ^c"),
        ("a.rs", "a\n    b\n      ^c", "\u{8}", "a\n    b\n    ^c"),
        ("a.rs", "a\n    b    ^c", "\u{8}", "a\n    b   ^c"),
        ("a.rs", "a\n\tb\n\t  ^c", "\u{8}", "a\n\tb\n\t ^c"),
    ];
    for (path, before, keys, expected) in cases {
        let mut tab = open(path, before);
        type_keys(&mut tab, keys);
        assert_eq!(show(&tab), expected, "{path} {before:?} + {keys:?}");
    }
}
