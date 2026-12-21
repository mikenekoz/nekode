use super::*;
use std::sync::mpsc;
use std::time::Duration;

/// 搜完为止：每处匹配的 (行, 列)，或者错误信息。
fn search(
    text: &str,
    pattern: &str,
    case_sensitive: bool,
    is_regex: bool,
) -> Result<Vec<(usize, usize)>, String> {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let service = SearchService::new(runtime.handle().clone());
    let (tx, rx) = mpsc::sync_channel(64);
    let _task = service.search_in_rope(
        Rope::from_str(text),
        pattern.to_string(),
        case_sensitive,
        is_regex,
        tx,
    );
    let mut found = Vec::new();
    loop {
        match rx
            .recv_timeout(Duration::from_secs(2))
            .expect("search finishes")
        {
            SearchMessage::Matches { matches, .. } => {
                found.extend(matches.iter().map(|m| (m.line, m.col)));
            }
            SearchMessage::Complete { total, .. } => {
                assert_eq!(total, found.len());
                return Ok(found);
            }
            SearchMessage::Error { message, .. } => return Err(message),
            SearchMessage::Cancelled { .. } => panic!("search was cancelled"),
        }
    }
}

#[test]
fn literal_search_reports_every_match() {
    assert_eq!(
        search("hello world hello", "hello", true, false),
        Ok(vec![(0, 0), (0, 12)])
    );
    assert_eq!(
        search("Hello\nhello", "HELLO", false, false),
        Ok(vec![(0, 0), (1, 0)])
    );
}

#[test]
fn regex_search_tracks_lines_and_columns() {
    let text = "let a1 = 1;\n\n  let b22 = a1;\n";
    assert_eq!(
        search(text, r"[ab]\d+", true, true),
        Ok(vec![(0, 4), (2, 6), (2, 12)])
    );
}

#[test]
fn regex_search_can_ignore_case_and_return_nothing() {
    assert_eq!(
        search("Foo foo", "FOO", false, true),
        Ok(vec![(0, 0), (0, 4)])
    );
    assert_eq!(search("Foo foo", "bar", true, true), Ok(vec![]));
}

#[test]
fn invalid_regex_is_reported() {
    let error = search("text", "(", true, true).unwrap_err();
    assert!(error.starts_with("Invalid regex"), "{error}");
}

#[test]
fn dropping_the_task_cancels_the_search() {
    let task = SearchTask::new();
    let cancelled = task.cancelled_flag();
    assert!(!cancelled.load(Ordering::Relaxed));
    drop(task);
    assert!(cancelled.load(Ordering::Relaxed));
}
