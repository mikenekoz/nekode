use super::*;

fn find(pattern: &str, is_regex: bool, text: &str) -> Vec<Match> {
    let query = SearchQuery {
        pattern: pattern.to_string(),
        case_sensitive: true,
        is_regex,
        whole_word: false,
    };
    query.compile().unwrap().find(text).collect()
}

fn found_texts<'t>(pattern: &str, is_regex: bool, text: &'t str) -> Vec<&'t str> {
    let matches = find(pattern, is_regex, text).into_iter();
    matches.map(|found| &text[found.start..found.end]).collect()
}

#[test]
fn literal_text_is_not_treated_as_a_regex() {
    assert_eq!(found_texts("a.b(", false, "axb( a.b("), ["a.b("]);
}

#[test]
fn matches_do_not_overlap() {
    let starts: Vec<_> = find("aa", false, "aaaaa").iter().map(|m| m.start).collect();
    assert_eq!(starts, [0, 2]);
}

#[test]
fn case_is_ignored_unless_asked_for() {
    let mut query = SearchQuery {
        pattern: "straße".to_string(),
        ..SearchQuery::default()
    };
    let text = "Straße STRAßE straße";
    assert_eq!(query.compile().unwrap().find(text).count(), 3);
    query.case_sensitive = true;
    assert_eq!(query.compile().unwrap().find(text).count(), 1);
}

#[test]
fn reports_line_and_byte_column() {
    let text = "x\n中x\r\n\n  x x";
    let places: Vec<_> = find("x", false, text)
        .iter()
        .map(|m| (m.line, m.col))
        .collect();
    assert_eq!(places, [(0, 0), (1, 3), (3, 2), (3, 4)]);
}

#[test]
fn a_match_across_lines_does_not_confuse_the_next_one() {
    let places: Vec<_> = find(r"a\nb|c", true, "a\nb c")
        .iter()
        .map(|m| (m.line, m.col))
        .collect();
    assert_eq!(places, [(0, 0), (1, 2)]);
}

#[test]
fn line_anchors_work_with_windows_line_endings() {
    assert_eq!(
        found_texts(r"^\w+$", true, "one\r\ntwo\r\n"),
        ["one", "two"]
    );
}

#[test]
fn empty_matches_are_skipped() {
    assert_eq!(found_texts("a*", true, "baab"), ["aa"]);
}

#[test]
fn a_broken_regex_says_what_is_wrong() {
    let query = SearchQuery {
        pattern: "(a".to_string(),
        case_sensitive: false,
        is_regex: true,
        whole_word: false,
    };
    assert_eq!(
        query.compile().unwrap_err(),
        "Invalid regex: unclosed group"
    );
}

#[test]
fn replacement_expands_groups_only_for_a_regex() {
    let text = "key: value";
    let mut query = SearchQuery {
        pattern: r"(\w+): (\w+)".to_string(),
        case_sensitive: true,
        is_regex: true,
        whole_word: false,
    };
    let matcher = query.compile().unwrap();
    let found = matcher.find(text).next().unwrap();
    assert_eq!(matcher.replacement(text, &found, "$2=$1"), "value=key");

    query.pattern = "key".to_string();
    query.is_regex = false;
    let matcher = query.compile().unwrap();
    let found = matcher.find(text).next().unwrap();
    assert_eq!(matcher.replacement(text, &found, "$1"), "$1");
}
