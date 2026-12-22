use super::*;
use crate::core::Command;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

const OLD: &str = "zero\none\ntwo\nthree\nfour\nfive\n";

fn open(old: &str, now: &str) -> EditorTabState {
    let id = crate::kernel::editor::TabId::new(1);
    let config = EditorConfig::default();
    let mut tab = EditorTabState::from_file(id, PathBuf::from("a.txt"), now, &config);
    tab.set_committed_text(Some(Rope::from_str(old)), 4);
    tab
}

/// 各行的标记：`+` 加上的，`~` 改过的，`^` 上面删了，`_` 下面删了。
fn marks(tab: &EditorTabState) -> String {
    let mark = |line| match tab.line_change(line) {
        None => '.',
        Some(LineChange::Added) => '+',
        Some(LineChange::Modified) => '~',
        Some(LineChange::DeletedAbove) => '^',
        Some(LineChange::DeletedBelow) => '_',
    };
    (0..tab.buffer.len_lines()).map(mark).collect()
}

/// 屏幕上的各行，旧内容前面加 `-`，摊开后的第一行写成 `[改动]`。
fn screen(tab: &EditorTabState) -> Vec<String> {
    let rows = tab.screen_rows(&tab.viewport).into_iter();
    rows.map(|row| match tab.old_row(row) {
        Some(OldRow::Header(_)) => "[change]".to_string(),
        Some(OldRow::Line(old)) => {
            format!("-{}", tab.changes().unwrap().old_line(old, &(0..80), 4).0)
        }
        None => tab.buffer.line(row.line).to_string(),
    })
    .collect()
}

#[test]
fn lines_are_marked_against_the_last_commit() {
    let cases = [
        (OLD, "......."),
        ("zero\nONE\ntwo\nthree\nfour\nfive\n", ".~....."),
        ("zero\none\nnew\nnew\ntwo\nthree\nfour\nfive\n", "..++....."),
        ("zero\nthree\nfour\nfive\n", ".^..."),
        ("one\ntwo\nthree\nfour\nfive\n", "^....."),
        ("zero\none", "._"),
    ];
    for (now, expected) in cases {
        assert_eq!(marks(&open(OLD, now)), expected, "{now:?}");
    }
    let mut tab = open(OLD, "x\n");
    tab.set_committed_text(None, 4);
    assert_eq!(marks(&tab), "..", "not committed");
}

#[test]
fn old_code_opens_above_the_change() {
    let mut tab = open(OLD, "ZERO\none\ntwo\nfour\nfive\n");
    assert!(!tab.toggle_change(1, 4), "nothing changed there");
    // 屏幕最上面那行的旧内容也要看得到。
    assert!(tab.toggle_change(0, 4));
    assert_eq!(
        screen(&tab),
        ["[change]", "-zero", "ZERO", "one", "two", "four", "five", ""]
    );
    assert!(tab.toggle_change(3, 4));
    assert_eq!(screen(&tab)[5..8], ["[change]", "-three", "four"]);

    // 在上面加一行，摊开的那处跟着往下走。
    tab.buffer.set_cursor(2, 0);
    let edit = (tab.buffer.pos_to_char((2, 0)), "new\n".to_string());
    tab.replace_ranges(vec![(edit.0..edit.0, edit.1)], 4);
    assert_eq!(
        screen(&tab)[4..9],
        ["new", "two", "[change]", "-three", "four"]
    );

    assert!(tab.close_changes(4));
    assert_eq!(screen(&tab)[..2], ["ZERO", "one"]);

    let mut tab = open(OLD, "zero\none");
    assert!(tab.toggle_change(1, 4));
    assert_eq!(
        screen(&tab),
        ["zero", "one", "[change]", "-two", "-three", "-four", "-five", "-"]
    );
}

#[test]
fn a_change_can_be_reverted_and_the_revert_undone() {
    let now = "zero\nONE\ntwo\nfour\nfive\n";
    let mut tab = open(OLD, now);
    assert!(tab.revert_change(1, 4));
    assert_eq!(tab.buffer.text(), "zero\none\ntwo\nfour\nfive\n");
    assert!(tab.revert_change(3, 4));
    assert_eq!(tab.buffer.text(), OLD);
    assert_eq!(marks(&tab), ".......");
    assert!(!tab.revert_change(3, 4));
    for _ in 0..2 {
        tab.apply_command(Command::Undo, 0, &EditorConfig::default());
    }
    assert_eq!(tab.buffer.text(), now);
    assert_eq!(marks(&tab), ".~.^..");
}

#[test]
fn next_change_wraps_around() {
    let tab = open(OLD, "zero\nONE\ntwo\nthree\nFOUR\nfive\n");
    let next = |line, forward| tab.next_change(line, forward).unwrap();
    assert_eq!([next(0, true), next(1, true), next(4, true)], [1, 4, 1]);
    assert_eq!([next(4, false), next(2, false), next(0, false)], [1, 1, 4]);
    assert_eq!(open(OLD, OLD).next_change(0, true), None);
}

#[test]
fn only_the_replaced_words_stand_out() {
    let mut tab = open("let a = one(1);\n", "let a = two(1);\n");
    assert_eq!(tab.added_words(0), None, "only while the old code shows");
    tab.toggle_change(0, 4);
    let added = tab.added_words(0).unwrap();
    let (removed, _) = tab.changes().unwrap().replaced_words(0, tab.buffer.rope());
    let texts = |line: &str, words: &[Range<usize>]| -> Vec<String> {
        words
            .iter()
            .map(|word| line[word.clone()].to_string())
            .collect()
    };
    assert_eq!(texts("let a = two(1);", &added), ["two"]);
    assert_eq!(texts("let a = one(1);", &removed), ["one"]);

    let mut tab = open("alpha\n", "something else\n");
    tab.toggle_change(0, 4);
    assert_eq!(tab.added_words(0), Some(vec![]), "nothing in common");
}

#[test]
fn changes_in_some_lines_are_the_same_as_in_the_whole_file() {
    let old: String = (0..40).map(|n| format!("line {n}\n")).collect();
    // 改过的、加上的、删掉的都有，最后一处删在文件末尾。
    let now = (0..38).filter(|n| !(20..23).contains(n)).map(|n| match n {
        3..=8 => format!("new {n}\n"),
        12 => "line 12\nmore\nmore\n".to_string(),
        37 => "line 37".to_string(),
        n => format!("line {n}\n"),
    });
    let tab = open(&old, &now.collect::<String>());
    let len = tab.buffer.len_lines();
    let all = |lines: Range<usize>| -> Vec<(usize, LineChange)> {
        let marks = lines.filter_map(|line| Some((line, tab.line_change(line)?)));
        marks.collect()
    };
    assert!(all(0..len).len() > 9);
    assert!(all(len - 1..len).len() == 1);
    for start in 0..len {
        for end in start..=len + 2 {
            assert_eq!(tab.line_changes(start..end), all(start..end.min(len)));
        }
    }
}
