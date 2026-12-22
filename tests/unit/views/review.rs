use super::*;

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
        ReviewRow::Blank => String::new(),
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
