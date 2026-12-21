use super::*;

fn used(ranker: &CompletionRanker, language: LanguageId, label: &str, kind: u32) -> Option<u64> {
    ranker
        .last_used(language)
        .get(&(label, Some(kind)))
        .copied()
}

#[test]
fn using_an_item_again_makes_it_the_most_recent() {
    let mut ranker = CompletionRanker::default();
    for label in ["printf", "puts", "printf"] {
        ranker.record(LanguageId::C, label, Some(3));
    }
    assert!(used(&ranker, LanguageId::C, "printf", 3) > used(&ranker, LanguageId::C, "puts", 3));
}

#[test]
fn languages_and_kinds_are_kept_apart() {
    let mut ranker = CompletionRanker::default();
    ranker.record(LanguageId::Rust, "map", Some(2));
    assert!(used(&ranker, LanguageId::Rust, "map", 2).is_some());
    assert_eq!(used(&ranker, LanguageId::Rust, "map", 6), None);
    assert_eq!(used(&ranker, LanguageId::Python, "map", 2), None);
}

#[test]
fn the_oldest_items_are_dropped_when_full() {
    let mut ranker = CompletionRanker::default();
    for i in 0..MAX_ITEMS_PER_LANGUAGE + 10 {
        ranker.record(LanguageId::C, &format!("item_{i}"), Some(1));
    }
    let kept = ranker.last_used(LanguageId::C);
    assert_eq!(kept.len(), MAX_ITEMS_PER_LANGUAGE);
    assert!(!kept.contains_key(&("item_9", Some(1))));
    assert!(kept.contains_key(&("item_10", Some(1))));
}

#[test]
fn history_survives_saving_and_loading() {
    // 已经发布过的文件格式，不能改。
    let saved = r#"{"languages":[{"language":"Cpp","frequency":{"items":[
        {"label":"begin()","kind":2,"score":2167.0},{"label":"end()","kind":2,"score":2169.0}]}}]}"#;
    let mut ranker: CompletionRanker = serde_json::from_str(saved).unwrap();
    assert!(!ranker.is_dirty());

    ranker.record(LanguageId::Cpp, "begin()", Some(2));
    assert!(ranker.is_dirty());
    let json = serde_json::to_string(&ranker).unwrap();
    let ranker: CompletionRanker = serde_json::from_str(&json).unwrap();
    assert_eq!(used(&ranker, LanguageId::Cpp, "begin()", 2), Some(2170));
    assert_eq!(used(&ranker, LanguageId::Cpp, "end()", 2), Some(2169));
}
