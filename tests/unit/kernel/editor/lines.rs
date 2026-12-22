use super::super::marked::{open, run, show};
use crate::core::Command::{self, *};

#[test]
fn editing_whole_lines() {
    type Case<'a> = (&'a str, &'a str, &'a [Command], &'a str);
    let cases: &[Case] = &[
        // 缩进：空行不动，整段还选着。
        ("a.rs", "~a\n\nb\n^c", &[InsertTab], "~\ta\n\n\tb\n^c"),
        ("a.rs", "~a\n\n  b\n^c", &[InsertTab], "~  a\n\n    b\n^c"),
        ("a.rs", "a\n  b\n    c^", &[Outdent], "a\n  b\n  c^"),
        ("a.rs", "~\ta\n\n\t  b\n^c", &[Outdent], "~a\n\n  b\n^c"),
        ("a.rs", "~a\n\n  b\n^c", &[Outdent], "~a\n\nb\n^c"),
        ("a.c", "\t\ta^", &[Outdent], "a^"),
        // 注释：和最浅的一行对齐，空行不动；有一行不是注释就全部再加一层。
        (
            "a.rs",
            "~\tif x {\n\n\t\ty();\n\t}\n^",
            &[ToggleComment],
            "~\t// if x {\n\n\t// \ty();\n\t// }\n^",
        ),
        ("a.rs", "\t//a^b", &[ToggleComment], "\ta^b"),
        ("a.py", "~# a\nb^", &[ToggleComment], "~# # a\n# b^"),
        (
            "a.html",
            "  <p^>中</p>",
            &[ToggleComment],
            "  <!-- <p^>中</p> -->",
        ),
        (
            "a.html",
            "  <!-- <p^>中</p> -->",
            &[ToggleComment],
            "  <p^>中</p>",
        ),
        // 光标在末尾时留在注释里面；组合字符不影响位置。
        (
            "a.css",
            "e\u{301}👍🏽^",
            &[ToggleComment],
            "/* e\u{301}👍🏽^ */",
        ),
        (
            "a.css",
            "/* e\u{301}👍🏽 */^",
            &[ToggleComment],
            "e\u{301}👍🏽^",
        ),
        // 在空行上开始写注释。
        ("a.rs", "^\n", &[ToggleComment], "// ^\n"),
        ("a.css", "^\n", &[ToggleComment], "/* ^ */\n"),
        // 移动：选区跟着走，到头就不动了，换行符留在原处。
        (
            "a.txt",
            "one\n~two\nthree\n^four",
            &[MoveLineDown, MoveLineDown],
            "one\nfour\n~two\nthree^",
        ),
        (
            "a.txt",
            "a\n~b\nc^\nd",
            &[MoveLineUp, MoveLineUp],
            "~b\nc^\na\nd",
        ),
        ("a.txt", "a\r\nb\nc^", &[MoveLineUp], "a\r\nc^\nb"),
        ("a.txt", "a\r\nb^\nc", &[MoveLineUp], "b^\r\na\nc"),
        ("a.txt", "a\n^b\nc\n^d\n", &[MoveLineUp], "^b\na\n^d\nc\n"),
        // 复制：光标留在下面或上面那一份。
        ("a.txt", "a\nb^", &[DuplicateLineDown], "a\nb\nb^"),
        ("a.txt", "a^\r\nb", &[DuplicateLineDown], "a\r\na^\r\nb"),
        ("a.txt", "a^\nb", &[DuplicateLineUp], "a^\na\nb"),
        (
            "a.txt",
            "a^\nb\n^c",
            &[DuplicateLineDown],
            "a\na^\nb\nc\n^c",
        ),
    ];
    for (path, before, commands, after) in cases {
        let mut tab = open(path, before);
        for command in *commands {
            run(&mut tab, command.clone());
        }
        assert_eq!(show(&tab), *after, "{path}: {before:?} {commands:?}");
        assert!(run(&mut tab, Undo));
        assert_eq!(tab.buffer.text(), open(path, before).buffer.text());
        assert!(!run(&mut tab, Undo), "one undo step: {before:?}");
    }
}
