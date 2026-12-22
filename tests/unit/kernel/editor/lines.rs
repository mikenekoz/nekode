use super::super::marked::{open, run, show};
use crate::core::Command::{self, *};

#[test]
fn editing_whole_lines() {
    type Case<'a> = (&'a str, &'a str, &'a [Command], &'a str);
    let cases: &[Case] = &[
        // 缩进：空行不动，整段还选着。
        ("a.c", "~a\n\nb\n^c", &[InsertTab], "~\ta\n\n\tb\n^c"),
        ("a.rs", "~a\n\n  b\n^c", &[InsertTab], "~  a\n\n    b\n^c"),
        ("a.rs", "a\n  b\n    c^", &[Outdent], "a\n  b\n  c^"),
        ("a.rs", "~\ta\n\n\t  b\n^c", &[Outdent], "~a\n\n  b\n^c"),
        ("a.rs", "~a\n\n  b\n^c", &[Outdent], "~a\n\nb\n^c"),
        ("a.c", "\t\ta^", &[Outdent], "a^"),
        // 注释：和最浅的一行对齐，空行不动；有一行不是注释就全部再加一层。
        (
            "a.rs",
            "~\tif x {\n\n\t\ty();\n\t}\n^",
            &[Command::TOGGLE_COMMENT],
            "~\t// if x {\n\n\t// \ty();\n\t// }\n^",
        ),
        ("a.rs", "\t//a^b", &[Command::TOGGLE_COMMENT], "\ta^b"),
        (
            "a.py",
            "~# a\nb^",
            &[Command::TOGGLE_COMMENT],
            "~# # a\n# b^",
        ),
        (
            "a.html",
            "  <p^>中</p>",
            &[Command::TOGGLE_COMMENT],
            "  <!-- <p^>中</p> -->",
        ),
        (
            "a.html",
            "  <!-- <p^>中</p> -->",
            &[Command::TOGGLE_COMMENT],
            "  <p^>中</p>",
        ),
        // 光标在末尾时留在注释里面；组合字符不影响位置。
        (
            "a.css",
            "e\u{301}👍🏽^",
            &[Command::TOGGLE_COMMENT],
            "/* e\u{301}👍🏽^ */",
        ),
        (
            "a.css",
            "/* e\u{301}👍🏽 */^",
            &[Command::TOGGLE_COMMENT],
            "e\u{301}👍🏽^",
        ),
        // 在空行上开始写注释。
        ("a.rs", "^\n", &[Command::TOGGLE_COMMENT], "// ^\n"),
        ("a.css", "^\n", &[Command::TOGGLE_COMMENT], "/* ^ */\n"),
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
        ("a.txt", "a\n^\nb", &[MoveLineDown], "a\nb\n^"),
        ("a.txt", "a\n^\nb", &[MoveLineUp], "^\na\nb"),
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

#[test]
fn copied_code_says_where_it_is_from() {
    let copied = |path: &str, marked: &str| {
        let pieces = open(path, marked).lines_with_location(path).into_iter();
        let (places, texts): (Vec<_>, Vec<_>) = pieces.unzip();
        (places.join(" "), texts.join("\n"))
    };
    let cases = [
        // 没有选区就是光标那一行，保留缩进。
        (
            "a.rs",
            "a\n\tb^b\nc",
            "a.rs:2",
            "a.rs:2\n```rust\n\tbb\n```\n",
        ),
        // 选了半行也补成整行；停在行首的那一行不算。换行符统一成 \n。
        (
            "a.cpp",
            "a\r\nb~b\r\ncc\r\n^d",
            "a.cpp:2-3",
            "a.cpp:2-3\n```c++\nbb\ncc\n```\n",
        ),
        // 每段各写各的位置，相邻的并成一段。
        (
            "a.txt",
            "a^\nb^\nc\nd^",
            "a.txt:1-2 a.txt:4",
            "a.txt:1-2\n```\na\nb\n```\n\na.txt:4\n```\nd\n```\n",
        ),
        // 代码里自己有围栏，外面的就更长。
        (
            "a.md",
            "~```rust\nx\n```^",
            "a.md:1-3",
            "a.md:1-3\n````markdown\n```rust\nx\n```\n````\n",
        ),
    ];
    for (path, marked, places, text) in cases {
        let expected = (places.to_string(), text.to_string());
        assert_eq!(copied(path, marked), expected, "{path}: {marked:?}");
    }
}
