use super::*;

fn best<'a>(query: &str, candidates: &[&'a str]) -> &'a str {
    let score = |text: &str| fuzzy_match_path(query, text).map(|found| found.score);
    let ranked = candidates.iter().filter(|text| score(text).is_some());
    ranked.max_by_key(|text| score(text)).expect("no match")
}

fn marked(query: &str, text: &str) -> String {
    let found = fuzzy_match(query, text).expect("no match");
    let chars = text.char_indices();
    let mark = |(at, ch): (usize, char)| match found.positions.contains(&at) {
        true => format!("[{ch}]"),
        false => ch.to_string(),
    };
    chars.map(mark).collect()
}

#[test]
fn letters_must_appear_in_order() {
    assert!(fuzzy_match("tgs", "Toggle Sidebar").is_some());
    assert!(fuzzy_match("sgt", "Toggle Sidebar").is_none());
    assert!(fuzzy_match("", "anything").is_some());
}

#[test]
fn word_starts_and_runs_are_preferred() {
    assert_eq!(
        marked("ts", "Notes: Toggle Sidebar"),
        "Notes: [T]oggle [S]idebar"
    );
    assert_eq!(marked("side", "s i d e side"), "s i d e [s][i][d][e]");
    assert_eq!(marked("gb", "getBuffer"), "[g]et[B]uffer");
}

#[test]
fn words_match_in_any_order() {
    assert_eq!(
        marked("def go", "LSP: Go to Definition"),
        "LSP: [G][o] to [D][e][f]inition"
    );
}

#[test]
fn positions_are_byte_offsets() {
    let found = fuzzy_match("件b", "文件ab").unwrap();
    assert_eq!(found.positions, [3, 7]);
}

#[test]
fn file_names_beat_folder_names() {
    let files = [
        "editor/a.rs",
        "src/kernel/editor.rs",
        "src/editor/reducer.rs",
    ];
    assert_eq!(best("editor", &files), "src/kernel/editor.rs");
    assert_eq!(best("editor/red", &files), "src/editor/reducer.rs");
    assert_eq!(best("src red", &files), "src/editor/reducer.rs");
}
