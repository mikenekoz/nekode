use super::*;
use std::io::Cursor;

fn search(reader: impl Read, config: &SearchConfig) -> Vec<Match> {
    let mut matches = Vec::new();
    StreamSearcher::new(reader, config)
        .search_with(
            |m| {
                matches.push(m);
                Ok(())
            },
            || false,
        )
        .unwrap();
    matches
}

#[test]
fn test_literal_search() {
    let data = b"hello world hello";
    let config = SearchConfig::literal("hello", true);
    let reader = Cursor::new(data);
    let matches = search(reader, &config);

    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].start, 0);
    assert_eq!(matches[1].start, 12);
}

#[test]
fn test_case_insensitive() {
    let data = b"Hello HELLO hello";
    let config = SearchConfig::literal("hello", false);
    let reader = Cursor::new(data);
    let matches = search(reader, &config);

    assert_eq!(matches.len(), 3);
}

#[test]
fn test_line_numbers() {
    let data = b"line1\nline2 hello\nline3";
    let config = SearchConfig::literal("hello", true);
    let reader = Cursor::new(data);
    let matches = search(reader, &config);

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].line, 1);
    assert_eq!(matches[0].col, 6);
}

#[test]
fn test_rope_reader() {
    let rope = ropey::Rope::from_str("hello world hello");
    let config = SearchConfig::literal("hello", true);
    let reader = RopeReader::new(&rope);
    let matches = search(reader, &config);

    assert_eq!(matches.len(), 2);
}

#[test]
fn test_empty_pattern() {
    let data = b"hello";
    let config = SearchConfig::literal("", true);
    let reader = Cursor::new(data);
    let matches = search(reader, &config);

    assert!(matches.is_empty());
}

#[test]
fn test_long_pattern_over_buffer_size() {
    let pattern = "a".repeat(BUFFER_SIZE + 10);
    let config = SearchConfig::literal(&pattern, true);
    let reader = Cursor::new(pattern.into_bytes());
    let matches = search(reader, &config);

    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].start, 0);
    assert_eq!(matches[0].end, BUFFER_SIZE + 10);
}
