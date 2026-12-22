use super::super::marked::{open, run, show};
use super::*;
use crate::core::Command;
use crate::kernel::editor::TabId;
use crate::kernel::language::IndentUnit::{Spaces, Tabs};
use crate::kernel::services::ports::EditorConfig;

/// 展开后的文字，和各占位符的 `(编号, 默认值)`。
fn parsed(source: &str) -> (String, Vec<(u32, String)>) {
    let Snippet { text, tabstops } = Snippet::parse(source);
    let chars: Vec<char> = text.chars().collect();
    let tabstops = tabstops
        .iter()
        .map(|stop| (stop.index, chars[stop.start..stop.end].iter().collect()));
    let tabstops = tabstops.collect();
    (text, tabstops)
}

#[test]
fn placeholders_are_expanded_in_jump_order() {
    let cases = [
        ("foo$1bar$0", "foobar", vec![(1, ""), (0, "")]),
        (
            "$0 ${2:b} ${1:a}",
            " b a",
            vec![(1, "a"), (2, "b"), (0, "")],
        ),
        ("x${1|a,b|}y", "xay", vec![(1, "a")]),
        ("$1 = ${1:名字}", " = 名字", vec![(1, "名字")]),
        ("${1:f(${2:x})}", "f(x)", vec![(1, "f(x)"), (2, "x")]),
        ("${TM_FILENAME:main}", "main", vec![]),
        ("${1/(.*)/$1/}!", "!", vec![(1, "")]),
        (r"\$1 \} \n", r"$1 } \n", vec![]),
        ("cost $ 5 ${", "cost $ 5 ", vec![]),
    ];
    for (source, text, tabstops) in cases {
        let tabstops = tabstops
            .iter()
            .map(|(index, text)| (*index, text.to_string()));
        assert_eq!(
            parsed(source),
            (text.to_string(), tabstops.collect()),
            "{source}"
        );
    }
}

#[test]
fn later_lines_take_the_indent_of_the_line_they_are_inserted_into() {
    let snippet = Snippet::parse("m() {\r\n\t$0\n}");
    assert_eq!(snippet.clone().placed("", "\n", Tabs(1)), snippet);
    let indented = Snippet::parse("m() {\n\t\t$0\n\t}");
    assert_eq!(snippet.clone().placed("\t", "\n", Tabs(1)), indented);
    let placed = snippet.placed("\t", "\r\n", Tabs(1));
    assert_eq!(placed.text, "m() {\r\n\t\t\r\n\t}");
    assert_eq!(placed.tabstops[0].start, 9);

    let aligned = Snippet::parse("foo\n\tbar\n\tbaz$0");
    assert_eq!(aligned.clone().placed("\t", "\n", Tabs(1)), aligned);
}

#[test]
fn leading_tabs_become_spaces_in_a_file_indented_with_spaces() {
    let snippet = Snippet::parse("m() {\n\t\t$1a\t|\n}$0").placed("  ", "\n", Spaces(2));
    assert_eq!(snippet.text, "m() {\n      a\t|\n  }");
    let starts: Vec<usize> = snippet.tabstops.iter().map(|stop| stop.start).collect();
    assert_eq!(starts, [12, 19]);
}

/// 在空文件里插入片段。
fn inserted(source: &str) -> EditorTabState {
    let config = EditorConfig::default();
    let mut tab = EditorTabState::from_file(TabId::new(1), "a.rs".into(), "", &config);
    let snippet = Snippet::parse(source);
    tab.insert_snippet(0..0, &snippet, Vec::new(), 4);
    tab
}

fn press(tab: &mut EditorTabState, command: Command) {
    tab.apply_command(command, 0, &EditorConfig::default());
}

fn selected(tab: &EditorTabState) -> String {
    tab.buffer.get_selection_text().unwrap_or_default()
}

#[test]
fn a_snippet_replaces_its_range_along_with_other_edits() {
    let insert = |marked: &str, range, source: &str, others: &[(Range<usize>, &str)]| {
        let mut tab = open("a.rs", marked);
        let others = others
            .iter()
            .map(|(range, text)| (range.clone(), text.to_string()));
        tab.insert_snippet(range, &Snippet::parse(source), others.collect(), 4);
        let shown = show(&tab);
        run(&mut tab, Command::Undo);
        assert_eq!(tab.buffer.text(), open("a.rs", marked).buffer.text());
        shown
    };
    let import = [(0..0, "use b;\n"), (4..5, "")];
    assert_eq!(insert("a fo^;", 2..4, "foo", &import), "use b;\na foo^");
    assert_eq!(
        insert("a fo^;", 2..4, "f(${1:x})", &import),
        "use b;\na f(~x^)"
    );
    // 连光标后面的部分一起换掉时，光标也停在末尾。
    assert_eq!(insert("fo^bar;", 0..5, "foobaz", &[]), "foobaz^;");
    // 和片段重叠的改动不要。
    assert_eq!(insert("fo^;", 0..2, "foo", &[(1..3, "x")]), "foo^;");
}

#[test]
fn tab_walks_through_the_placeholders() {
    let mut tab = inserted("fn ${1:name}(${2:arg}) { $0 }");
    assert_eq!(selected(&tab), "name");
    press(&mut tab, Command::InsertTab);
    assert_eq!(selected(&tab), "arg");
    press(&mut tab, Command::Outdent);
    assert_eq!(selected(&tab), "name");

    // 填写的内容和默认值不一样长，后面的占位符跟着移动。
    press(&mut tab, Command::InsertChar('f'));
    press(&mut tab, Command::InsertTab);
    assert_eq!(selected(&tab), "arg");
    press(&mut tab, Command::InsertTab);
    assert_eq!(tab.buffer.cursor(), (0, "fn f(arg) { ".len()));
    assert!(tab.active_tabstop().is_some());

    // 写到 `$0` 就结束了，Tab 恢复成缩进。
    press(&mut tab, Command::InsertChar('x'));
    assert!(tab.active_tabstop().is_none());
    press(&mut tab, Command::InsertTab);
    assert_eq!(tab.buffer.text(), "fn f(arg) { x    }");
}

#[test]
fn tab_after_the_last_placeholder_steps_over_the_bracket() {
    let mut tab = inserted("printf(${1:format})");
    press(&mut tab, Command::InsertTab);
    assert_eq!(show(&tab).trim_end(), "printf(format)^");

    let mut tab = inserted("printf(${1:format})");
    for ch in "\"hi".chars() {
        press(&mut tab, Command::InsertChar(ch));
    }
    press(&mut tab, Command::InsertTab);
    assert_eq!(show(&tab).trim_end(), "printf(\"hi\"^)");
    press(&mut tab, Command::InsertTab);
    assert_eq!(show(&tab).trim_end(), "printf(\"hi\")^");
}

#[test]
fn a_placeholder_inside_another_moves_with_it() {
    let mut tab = inserted("${1:f(${2:x})}; ${3:y}");
    press(&mut tab, Command::InsertTab);
    assert_eq!(selected(&tab), "x");
    press(&mut tab, Command::InsertChar('1'));
    press(&mut tab, Command::InsertChar('2'));
    press(&mut tab, Command::InsertTab);
    assert_eq!(selected(&tab), "y");
    assert_eq!(tab.buffer.text(), "f(12); y");
}

#[test]
fn editing_somewhere_else_ends_the_snippet() {
    let mut tab = inserted("a ${1:b} ${2:c}");
    tab.buffer.clear_selection();
    tab.buffer.set_cursor(0, 0);
    press(&mut tab, Command::InsertChar('x'));
    assert!(tab.active_tabstop().is_none());
}
