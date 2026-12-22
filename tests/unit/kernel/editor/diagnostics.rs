use super::*;
use crate::kernel::ProblemRange;
use std::path::PathBuf;

fn change(start: usize, deleted: &str, inserted: &str) -> TextChange {
    TextChange {
        start,
        deleted: deleted.into(),
        inserted: inserted.into(),
    }
}

fn problem(start: (u32, u32), end: (u32, u32), message: &str) -> ProblemItem {
    ProblemItem {
        path: PathBuf::from("a.rs"),
        range: ProblemRange {
            start_line: start.0,
            start_col: start.1,
            end_line: end.0,
            end_col: end.1,
        },
        severity: ProblemSeverity::Error,
        message: message.to_string(),
        source: None,
    }
}

fn marked(rope: &Rope, diagnostics: &TabDiagnostics) -> Vec<String> {
    let text = |item: &TabDiagnostic| rope.slice(item.start..item.end).to_string();
    diagnostics.items().iter().map(text).collect()
}

#[test]
fn columns_follow_the_negotiated_encoding() {
    let rope = Rope::from_str("let 😀名 = bad;\n");
    // `bad` 之前有 let␣😀名␣=␣：UTF-16 下 😀 占 2，UTF-8 下 😀 占 4、名占 3。
    for (encoding, start) in [
        (LspPositionEncoding::Utf16, 10),
        (LspPositionEncoding::Utf8, 14),
        (LspPositionEncoding::Utf32, 9),
    ] {
        let items = [problem((0, start), (0, start + 3), "x")];
        let diagnostics = TabDiagnostics::from_problems(&rope, &items, encoding);
        assert_eq!(marked(&rope, &diagnostics), ["bad"], "{encoding:?}");
    }
}

#[test]
fn markers_move_with_their_text() {
    let mut rope = Rope::from_str("aaa\nbad one\nccc\n");
    let mut diagnostics = TabDiagnostics::from_problems(
        &rope,
        &[problem((1, 0), (1, 3), "x")],
        LspPositionEncoding::Utf16,
    );
    let changes = [
        // 上方插入一行。
        change(0, "", "new\n"),
        // 紧贴标记左边、右边各插入内容，标记不扩大。
        change(8, "", "let "),
        change(15, "", "ly"),
        // 删掉上方一行。
        change(0, "new\n", ""),
    ];
    for change in changes {
        change.apply(&mut rope);
        diagnostics.apply_changes(&[change]);
        assert_eq!(marked(&rope, &diagnostics), ["bad"], "{rope}");
    }
}

#[test]
fn undo_puts_markers_back_and_deleting_the_text_removes_them() {
    let mut rope = Rope::from_str("one bad two\n");
    let mut diagnostics = TabDiagnostics::from_problems(
        &rope,
        &[problem((0, 4), (0, 7), "x"), problem((0, 8), (0, 11), "y")],
        LspPositionEncoding::Utf16,
    );
    let insert = change(0, "", "// ");
    let changes = [insert.clone(), insert.inverse()];
    changes.iter().for_each(|change| change.apply(&mut rope));
    diagnostics.apply_changes(&changes);
    assert_eq!(marked(&rope, &diagnostics), ["bad", "two"]);

    let delete = change(3, " bad ", "");
    delete.apply(&mut rope);
    diagnostics.apply_changes(&[delete]);
    assert_eq!(marked(&rope, &diagnostics), ["two"]);
}

#[test]
fn empty_and_out_of_range_positions_stay_visible_and_in_bounds() {
    let rope = Rope::from_str("abc\n\nx");
    let place = |line, col| {
        let items = [problem((line, col), (line, col), "x")];
        let diagnostics = TabDiagnostics::from_problems(&rope, &items, LspPositionEncoding::Utf16);
        let item = &diagnostics.items()[0];
        (item.start, item.end)
    };
    assert_eq!(place(0, 1), (1, 2));
    assert_eq!(place(0, 3), (2, 3), "行尾的空范围标在最后一个字符上");
    assert_eq!(place(1, 0), (4, 5), "空行标在换行符上");
    assert_eq!(place(99, 99), (5, 6));
}

#[test]
fn range_lookup_includes_markers_spanning_the_range() {
    let rope = Rope::from_str("aaaa\nbbbb\ncccc\n");
    let diagnostics = TabDiagnostics::from_problems(
        &rope,
        &[
            problem((0, 0), (2, 2), "long"),
            problem((2, 1), (2, 3), "short"),
        ],
        LspPositionEncoding::Utf16,
    );
    let found = |start, end| -> Vec<&str> {
        diagnostics
            .in_range(start, end)
            .map(|item| item.message.as_str())
            .collect()
    };
    assert_eq!(found(5, 10), ["long"]);
    assert_eq!(found(10, 15), ["long", "short"]);
    assert_eq!(found(13, 15), Vec::<&str>::new());
}

#[test]
fn navigation_wraps_around() {
    let rope = Rope::from_str("a b c\n");
    let diagnostics = TabDiagnostics::from_problems(
        &rope,
        &[problem((0, 0), (0, 1), "a"), problem((0, 4), (0, 5), "c")],
        LspPositionEncoding::Utf16,
    );
    let go = |offset, forward| diagnostics.next_from(offset, forward).unwrap().start;
    assert_eq!(go(0, true), 4);
    assert_eq!(go(4, true), 0);
    assert_eq!(go(4, false), 0);
    assert_eq!(go(0, false), 4);
}
