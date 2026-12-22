use super::*;
use crate::kernel::services::adapters::runtime::Task;
use crate::models::SearchQuery;
use std::fs;
use tempfile::{tempdir, TempDir};

fn workspace(files: &[(&str, &[u8])]) -> TempDir {
    let dir = tempdir().unwrap();
    for (name, content) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    dir
}

/// 每个文件的相对路径、各处匹配所在的行，以及是不是没搜完。
fn search(dir: &TempDir, pattern: &str) -> (Vec<(String, Vec<FoundLine>)>, bool) {
    let (task, reporter) = Task::new(None);
    search_workspace(dir.path(), &matcher(pattern), &reporter);
    let mut found = Vec::new();
    for message in task.results() {
        match message {
            GlobalSearchMessage::Found { files, .. } => found.extend(files),
            GlobalSearchMessage::Finished { is_truncated } => {
                let relative = |file: FileMatches| {
                    let path = file.path.strip_prefix(dir.path()).unwrap();
                    (path.to_string_lossy().into_owned(), file.matches)
                };
                return (found.into_iter().map(relative).collect(), is_truncated);
            }
        }
    }
    panic!("the search never finished");
}

fn matcher(pattern: &str) -> Matcher {
    let query = SearchQuery {
        pattern: pattern.to_string(),
        ..SearchQuery::default()
    };
    query.compile().unwrap()
}

#[test]
fn files_come_in_path_order() {
    let names: Vec<String> = (0..600).map(|i| format!("{i:03}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"Needle"[..])).collect();
    let (found, is_truncated) = search(&workspace(&files), "needle");
    let paths: Vec<String> = found.into_iter().map(|(path, _)| path).collect();
    assert_eq!(paths, names);
    assert!(!is_truncated);
}

#[test]
fn files_that_are_not_text_are_skipped() {
    let dir = workspace(&[
        ("binary", b"\0needle"),
        ("latin1.txt", b"needle \xe9"),
        ("plain.txt", b"needle"),
    ]);
    let (found, _) = search(&dir, "needle");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, "plain.txt");
}

fn counts(found: &[(String, Vec<FoundLine>)]) -> Vec<usize> {
    found.iter().map(|(_, matches)| matches.len()).collect()
}

#[test]
fn one_file_does_not_fill_the_whole_list() {
    let exactly = "x\n".repeat(MAX_FILE_MATCHES);
    let dir = workspace(&[("a.txt", exactly.as_bytes()), ("b.txt", b"x")]);
    let (found, is_truncated) = search(&dir, "x");
    assert_eq!(counts(&found), [MAX_FILE_MATCHES, 1]);
    assert!(!is_truncated);

    fs::write(dir.path().join("a.txt"), exactly + "x").unwrap();
    let (found, is_truncated) = search(&dir, "x");
    assert_eq!(counts(&found), [MAX_FILE_MATCHES, 1]);
    assert!(is_truncated);
}

#[test]
fn stops_when_there_are_too_many_matches() {
    let full = "x\n".repeat(MAX_FILE_MATCHES);
    let names: Vec<String> = (0..12).map(|i| format!("{i:02}.txt")).collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(|n| (n.as_str(), full.as_bytes()))
        .collect();
    let (found, is_truncated) = search(&workspace(&files), "x");
    assert_eq!(counts(&found).iter().sum::<usize>(), MAX_MATCHES);
    assert!(is_truncated);
}

#[test]
fn a_cancelled_search_stops_without_finishing() {
    let dir = workspace(&[("a.txt", b"x")]);
    let (task, reporter) = Task::new(None);
    drop(task);
    assert!(reporter.is_cancelled());
    search_workspace(dir.path(), &matcher("x"), &reporter);
}

fn shown(text: &str, pattern: &str) -> (String, String) {
    let at = matcher(pattern).find(text).next().unwrap();
    let line = found_line(text, at);
    let highlighted = line.text[line.highlight].to_string();
    (line.text, highlighted)
}

#[test]
fn found_line_drops_indentation_and_marks_the_match() {
    let text = format!("first\n{}let 名字 = value;\r\nlast\n", " ".repeat(40));
    let (line, highlighted) = shown(&text, "名字");
    assert_eq!(line, "let 名字 = value;");
    assert_eq!(highlighted, "名字");
}

#[test]
fn found_line_keeps_only_the_part_around_a_match_in_a_long_line() {
    // 往回取的那个位置落在某个汉字中间。
    let text = format!("x{} needle{}", "汉".repeat(33), "字".repeat(200));
    let (line, highlighted) = shown(&text, "needle");
    assert_eq!(highlighted, "needle");
    assert!(line.starts_with("…汉") && line.ends_with('字'));
    assert!(line.len() <= "…".len() + LINE_BYTES);
}

#[test]
fn a_match_longer_than_the_shown_line_is_cut() {
    let text = "ab".repeat(LINE_BYTES);
    let (line, highlighted) = shown(&text, &text);
    assert_eq!(line.len(), LINE_BYTES);
    assert_eq!(highlighted, line);
}
