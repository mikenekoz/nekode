use super::*;
use crate::kernel::editor::{EditorPaneState, EditorTabState, TabDiagnostics, TabId};
use crate::kernel::services::ports::{EditorConfig, LspPositionEncoding};
use crate::kernel::{ProblemItem, ProblemRange};
use crate::ui::backend::test::{Cell, TestBackend};
use crate::ui::backend::Backend;
use std::path::PathBuf;

type Mark = ((u32, u32), (u32, u32), ProblemSeverity, &'static str);

fn tab_with(content: &str, marks: &[Mark]) -> EditorTabState {
    let path = PathBuf::from("notes.txt");
    let mut tab = EditorTabState::from_file(
        TabId::new(1),
        path.clone(),
        content,
        &EditorConfig::default(),
    );
    let problems: Vec<ProblemItem> = marks
        .iter()
        .map(|&(start, end, severity, message)| ProblemItem {
            path: path.clone(),
            range: ProblemRange {
                start_line: start.0,
                start_col: start.1,
                end_line: end.0,
                end_col: end.1,
            },
            severity,
            message: message.to_string(),
            source: None,
        })
        .collect();
    let rope = tab.buffer.rope();
    tab.set_diagnostics(TabDiagnostics::from_problems(
        rope,
        &problems,
        LspPositionEncoding::Utf16,
    ));
    tab
}

/// 画出整个编辑区，返回每一行的单元格。
fn paint(tab: EditorTabState, width: u16, height: u16) -> Vec<Vec<Cell>> {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    pane.tabs.push(tab);
    let area = Rect::new(0, 0, width, height);
    let layout = crate::views::compute_editor_pane_layout(area, &pane, &config);
    let mut painter = Painter::new();
    crate::views::paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        Default::default(),
        None,
    );
    let mut backend = TestBackend::new(width, height);
    backend.draw(area, painter.cmds());
    let content = layout.content_area;
    (content.y..content.bottom())
        .map(|y| {
            (0..width)
                .map(|x| backend.buffer().cell(x, y).unwrap().clone())
                .collect()
        })
        .collect()
}

fn row_text(row: &[Cell]) -> String {
    row.iter().map(|cell| cell.symbol.as_str()).collect()
}

fn underlined(row: &[Cell]) -> String {
    row.iter()
        .filter(|cell| cell.style.mods.contains(Mod::UNDERCURL))
        .map(|cell| cell.symbol.as_str())
        .collect()
}

#[test]
fn marks_the_code_the_line_number_and_shows_the_worst_message() {
    let tab = tab_with(
        "let 名 = bad;\nfine\n",
        &[
            ((0, 4), (0, 5), ProblemSeverity::Warning, "unused"),
            (
                (0, 8),
                (0, 11),
                ProblemSeverity::Error,
                "not\n  found\n`#[warn(x)]` on by default",
            ),
        ],
    );
    let rows = paint(tab, 60, 6);
    let theme = Theme::default();

    assert_eq!(underlined(&rows[0]).replace(' ', ""), "名bad");
    let bad = rows[0].iter().find(|cell| cell.symbol == "b").unwrap();
    assert_eq!(bad.style.underline, Some(theme.error_fg));
    let number = rows[0].iter().find(|cell| cell.symbol == "1").unwrap();
    assert_eq!(number.style.fg, Some(theme.error_fg));
    assert!(row_text(&rows[0]).contains("bad;   ✕ not · found (+1)"));

    assert_eq!(underlined(&rows[1]), "");
    assert_eq!(row_text(&rows[1]).trim(), "2 fine");
}

#[test]
fn multi_line_marks_skip_indentation_and_report_once() {
    let tab = tab_with(
        "if x {\n    y\n}\n",
        &[((0, 0), (2, 1), ProblemSeverity::Warning, "always true")],
    );
    let rows = paint(tab, 60, 6);
    assert_eq!(underlined(&rows[0]), "if x {");
    assert_eq!(underlined(&rows[1]), "y");
    assert_eq!(underlined(&rows[2]), "}");
    assert!(row_text(&rows[0]).contains("▲ always true"));
    assert!(!row_text(&rows[1]).contains('▲'));
}

#[test]
fn hints_only_underline() {
    let tab = tab_with("abc\n", &[((0, 0), (0, 3), ProblemSeverity::Hint, "note")]);
    let rows = paint(tab, 40, 4);
    assert_eq!(underlined(&rows[0]), "abc");
    assert_eq!(row_text(&rows[0]).trim(), "1 abc");
}

#[test]
fn long_messages_are_cut_and_hidden_when_there_is_no_room() {
    let message = "expected one of many different things here";
    let marks = [
        ((0, 0), (0, 3), ProblemSeverity::Error, message),
        ((0, 1), (0, 2), ProblemSeverity::Error, "second"),
    ];
    let rows = paint(tab_with("abc\n", &marks), 30, 4);
    assert!(row_text(&rows[0]).trim_end().ends_with("… (+1)"));

    let rows = paint(tab_with("abc\n", &marks), 16, 4);
    assert_eq!(row_text(&rows[0]).trim(), "1 abc");
}

#[test]
fn marks_at_the_end_of_the_file_do_not_panic() {
    for content in ["", "a\n", "a"] {
        let tab = tab_with(content, &[((9, 9), (9, 9), ProblemSeverity::Error, "eof")]);
        let rows = paint(tab, 40, 4);
        assert!(rows.iter().any(|row| row_text(row).contains("✕ eof")));
    }
}

#[test]
fn messages_replace_the_type_hint_on_the_same_line() {
    let mut tab = tab_with(
        "abc\ndef\n",
        &[((0, 0), (0, 3), ProblemSeverity::Error, "bad")],
    );
    let hints = [vec![": u8".to_string()], vec!["x: u16".to_string()]];
    let version = tab.edit_version;
    assert!(tab.set_inlay_hints_from_slice(version, 0, 2, &hints));
    let rows = paint(tab, 40, 4);
    assert_eq!(row_text(&rows[0]).trim(), "1 abc   ✕ bad");
    assert_eq!(row_text(&rows[1]).trim(), "2 def  x: u16");
}
