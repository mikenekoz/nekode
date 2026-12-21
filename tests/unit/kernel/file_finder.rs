use super::*;

fn finder(files: &[&str]) -> FileFinder {
    let mut finder = FileFinder::default();
    finder.start();
    finder.set_files(files.iter().map(|file| file.to_string()).collect());
    finder
}

fn listed(finder: &FileFinder) -> Vec<&str> {
    finder
        .list
        .items()
        .iter()
        .map(|f| f.path.as_str())
        .collect()
}

#[test]
fn without_a_query_files_keep_their_order() {
    let finder = finder(&["src/recent.rs", "a.rs", "b.rs"]);
    assert_eq!(listed(&finder), ["src/recent.rs", "a.rs", "b.rs"]);
}

#[test]
fn shorter_paths_come_first_among_equal_matches() {
    let mut finder = finder(&["src/deep/mod.rs", "src/mod.rs", "README.md"]);
    finder.edit_query(|query| query.push_str("mod"));
    assert_eq!(listed(&finder), ["src/mod.rs", "src/deep/mod.rs"]);
}

#[test]
fn a_line_number_can_follow_the_name() {
    let mut finder = finder(&["src/main.rs"]);
    finder.edit_query(|query| query.push_str("main:12:3"));
    assert_eq!(listed(&finder), ["src/main.rs"]);
    assert_eq!(finder.position(), Some((12, Some(3))));
    finder.edit_query(|query| query.truncate("main:".len()));
    assert_eq!(finder.position(), None);
}
