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

#[test]
fn a_new_list_keeps_the_file_that_was_chosen() {
    let selected = |finder: &FileFinder| finder.list.selected().unwrap().path.clone();
    let list = |files: [&str; 4]| files.map(String::from).to_vec();
    let mut finder = finder(&["a.rs", "b.rs", "c.rs"]);
    finder.start();
    finder.set_files(list(["d.rs", "a.rs", "b.rs", "c.rs"]));
    assert_eq!(selected(&finder), "d.rs", "nothing was chosen");
    finder.start();
    finder.list.move_selection(-1);
    finder.set_files(list(["b.rs", "a.rs", "d.rs", "c.rs"]));
    assert_eq!(selected(&finder), "c.rs");
}

#[test]
fn the_previous_file_comes_first_before_the_new_list_arrives() {
    let mut finder = finder(&["a.rs", "b.rs", "c.rs"]);
    finder.set_recent(vec!["b.rs".into(), "a.rs".into()]);
    finder.start();
    finder.set_recent(vec!["a.rs".into(), "b.rs".into()]);
    assert_eq!(listed(&finder), ["a.rs", "b.rs", "c.rs"]);
    assert!(finder.scanning);
}
