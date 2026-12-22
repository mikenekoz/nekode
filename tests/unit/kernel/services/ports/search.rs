use super::*;
use crate::models::SearchQuery;

fn shown(text: &str, pattern: &str) -> (String, String) {
    let query = SearchQuery {
        pattern: pattern.to_string(),
        ..Default::default()
    };
    let at = query.compile().unwrap().find(text).next().unwrap();
    let line = FoundLine::new(text, at);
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
