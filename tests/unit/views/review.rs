use super::*;
use crate::ui::backend::test::TestBackend;
use crate::ui::backend::Backend;

fn file(name: &str, change: FileChange, old: Option<&str>, new: Option<&str>) -> ReviewFile {
    let rope = |text: Option<&str>| text.map(Rope::from_str);
    ReviewFile {
        path: PathBuf::from(name),
        label: name.to_string(),
        old_label: None,
        change,
        was_executable: false,
        is_unsaved: false,
        diff: Some(ReviewDiff::new(Path::new(name), rope(old), rope(new))),
    }
}

/// 第 1 到 `count` 行，`changes` 里的行换成别的内容，内容是空的就删掉。
fn numbered(count: usize, changes: &[(usize, &str)]) -> String {
    let line = |n: usize| match changes.iter().find(|(at, _)| *at == n) {
        Some((_, text)) => text.to_string(),
        None => format!("line {n}\n"),
    };
    (1..=count).map(line).collect()
}

/// 每行写成 `旧行号 新行号`，改动前面加 `*`。
fn show(files: &[ReviewFile], folds: &ReviewFolds, side_by_side: bool) -> Vec<String> {
    let number = |row: Option<usize>| row.map_or("-".to_string(), |row| (row + 1).to_string());
    let rows = review_rows(files, folds, side_by_side).into_iter();
    rows.map(|row| match row {
        ReviewRow::Blank | ReviewRow::About(_) => String::new(),
        ReviewRow::File(file) => files[file].label.clone(),
        ReviewRow::Note(_) => "note".to_string(),
        ReviewRow::Gap { line, len, .. } => format!("... {}+{len}", line + 1),
        ReviewRow::Line { hunk, old, new, .. } => {
            let mark = if hunk.is_some() { "*" } else { "" };
            format!("{mark}{} {}", number(old), number(new))
        }
    })
    .collect()
}

#[test]
fn only_changes_and_the_lines_around_them_are_shown() {
    let old = numbered(30, &[]);
    let new = numbered(30, &[(10, "x\ny\n"), (12, ""), (28, "z\n")]);
    let files = [file("a", FileChange::Modified, Some(&old), Some(&new))];
    let mut folds = ReviewFolds::default();
    let expected = [
        "a", "... 1+6", "7 7", "8 8", "9 9", "*10 10", "*- 11", "11 12", "*12 -", "13 13", "14 14",
        "15 15", "... 16+9", "25 25", "26 26", "27 27", "*28 28", "29 29", "30 30",
    ];
    assert_eq!(show(&files, &folds, true), expected);

    let stacked = show(&files, &folds, false);
    assert_eq!(stacked[5..8], ["*10 -", "*- 10", "*- 11"]);

    folds.expanded.insert((PathBuf::from("a"), 0));
    assert_eq!(show(&files, &folds, true)[..3], ["a", "1 1", "2 2"]);
    folds.closed.insert(PathBuf::from("a"));
    assert_eq!(show(&files, &folds, true), ["a"]);
}

#[test]
fn whole_files_and_files_without_changed_lines() {
    let files = [
        file("new", FileChange::Added, None, Some("a\nb\n")),
        file("gone", FileChange::Deleted, Some("a"), None),
        file("moved", FileChange::Renamed, Some("a\n"), Some("a\n")),
        file("empty", FileChange::Added, None, Some("")),
    ];
    assert_eq!(
        show(&files, &ReviewFolds::default(), true),
        ["new", "*- 1", "*- 2", "", "gone", "*1 -", "", "moved", "note", "", "empty", "note"]
    );
    assert_eq!(files[0].counts(), (2, 0));
    assert_eq!(files[1].counts(), (0, 1));
}

#[test]
fn a_gap_of_one_line_is_not_worth_hiding() {
    let old = numbered(12, &[]);
    let new = numbered(12, &[(1, "x\n"), (9, "y\n")]);
    let files = [file("a", FileChange::Modified, Some(&old), Some(&new))];
    let rows = show(&files, &ReviewFolds::default(), true);
    assert_eq!(rows[..9].join(","), "a,*1 1,2 2,3 3,4 4,5 5,6 6,7 7,8 8");
}

#[test]
fn a_long_changed_line_looks_the_same_wherever_it_is_scrolled_to() {
    let theme = crate::test_support::dark_theme();
    // 很长的一行每隔一段改一处，短的一行整行都算高亮，拿来对照。
    let words = |mark: &str, count: usize| -> String {
        let word = |n: usize| match n % 5 {
            2 => format!("\"{mark}\": 1, "),
            _ => "\"same\": 22, ".to_string(),
        };
        (0..count).map(word).collect()
    };
    let paint = |count: usize, skip: u32| {
        let (old, new) = (words("old", count), words("new", count));
        let (old, new) = (format!("{{{old}}}\n"), format!("{{{new}}}\n"));
        let files = [file("a.json", FileChange::Modified, Some(&old), Some(&new))];
        let diff = files[0].diff.as_ref().unwrap();
        let area = Rect::new(0, 0, 60, 1);
        let mut line = diff.line(Side::Now, 0, &(skip..skip + 60), 4);
        for words in diff.changed_words(&diff.hunks[0], Side::Now, 0) {
            line.mark_source(words, DocSpanKind::Added);
        }
        let mut painter = Painter::new();
        paint_doc_line(&mut painter, area, &line, skip, 4, &theme, Style::default());
        let mut backend = TestBackend::new(area.w, area.h);
        backend.draw(area, painter.cmds());
        let cells = (0..area.w).map(|x| backend.buffer().cell(x, 0).unwrap().clone());
        cells
            .map(|cell| (cell.symbol, cell.style))
            .collect::<Vec<_>>()
    };
    let (short, long) = (100, 1000);
    for skip in [0, 7, 130, 400] {
        let cells = paint(long, skip);
        assert_eq!(cells, paint(short, skip), "{skip}");
        assert!(cells
            .iter()
            .any(|(_, style)| style.bg == Some(theme.added_word_bg)));
    }
}

#[test]
fn a_commit_says_who_wrote_it_and_unfolds_its_whole_message() {
    let mut commit = Commit {
        hash: "1234567890".to_string(),
        short: "1234567".to_string(),
        base: Some("abcdefabcdef".to_string()),
        is_merge: false,
        author: "miku".to_string(),
        date: "2026-12-20 14:03".to_string(),
        age: "2 days ago".to_string(),
        subject: "Fix it".to_string(),
        body: String::new(),
    };
    let first = " ▸ miku · 2026-12-20 14:03 (2 days ago)";
    assert_eq!(about_commit(&commit, false, 80), [first]);
    commit.body = "- one two three\n\n  \tfour\u{1b}".to_string();
    let folded = about_commit(&commit, false, 80);
    assert_eq!(folded, [format!("{first} · 3 more lines")]);
    let shown = about_commit(&commit, true, 14);
    assert_eq!(
        shown[1..],
        [
            "",
            "   Fix it",
            "",
            "   - one two",
            "   three",
            "",
            "         four"
        ]
    );
    commit.is_merge = true;
    let merge = about_commit(&commit, false, 80);
    assert!(merge[0].contains("compared with its first parent abcdefa ·"));
}

#[test]
fn a_change_in_a_commit_cannot_be_reverted() {
    let row = Rect::new(0, 0, 60, 1);
    let has = |change, is_read_only| {
        let buttons = (0..60).filter_map(|x| review_button_at(change, is_read_only, row, x));
        let mut buttons: Vec<_> = buttons.collect();
        buttons.dedup();
        buttons
    };
    use ReviewButton::{Note, Open, Revert};
    assert_eq!(has(FileChange::Modified, false), [Note, Open, Revert]);
    assert_eq!(has(FileChange::Modified, true), [Note, Open]);
    assert_eq!(has(FileChange::Deleted, true), [Note]);
}
