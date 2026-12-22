use super::*;
use crate::models::Match;

/// 搜到 `files` 个文件，每个 `matches_per_file` 处匹配。
fn searched(files: usize, matches_per_file: usize) -> SearchState {
    let mut state = SearchState::default();
    state.list.set_view_height(20);
    let found = |line| FoundLine {
        at: Match {
            start: line * 8,
            end: line * 8 + 3,
            line,
            col: 0,
        },
        text: "abc".to_string(),
        highlight: 0..3,
    };
    let files = (0..files).map(|index| FileMatches {
        path: PathBuf::from(format!("file_{index}.rs")),
        matches: (0..matches_per_file).map(found).collect(),
    });
    state.apply_message(GlobalSearchMessage::Found {
        files: files.collect(),
        files_searched: 10,
    });
    state
}

fn rows_of(state: &SearchState, file: usize) -> usize {
    let in_file = |row: &&SearchResultItem| matches!(row, SearchResultItem::MatchLine { file_index, .. } if *file_index == file);
    state.list.items().iter().filter(in_file).count()
}

#[test]
fn collapsing_a_file_hides_its_matches_and_selects_the_header() {
    let mut state = searched(3, 3);
    let total = state.list.row_count();
    state.list.select(2); // 第一个文件的第二处匹配

    assert!(state.toggle_file(0));
    assert_eq!(state.list.row_count(), total - 3);
    assert_eq!(rows_of(&state, 0), 0);
    assert_eq!(state.list.selected_index(), 0);

    assert!(state.toggle_file(0));
    assert_eq!(state.list.row_count(), total);
    assert_eq!(rows_of(&state, 0), 3);
}

#[test]
fn toggling_an_earlier_file_keeps_the_same_row_selected() {
    let mut state = searched(4, 2);
    state.list.select(7);
    let selected = *state.list.selected().unwrap();

    assert!(state.toggle_file(1));
    assert_eq!(state.list.selected(), Some(&selected));
    assert!(state.toggle_file(1));
    assert_eq!(state.list.selected(), Some(&selected));
}

#[test]
fn toggling_on_a_match_row_does_nothing() {
    let mut state = searched(1, 2);
    state.list.select(1);
    assert!(!state.toggle_selected_file());
    state.list.select(0);
    assert!(state.toggle_selected_file());
}

#[test]
fn a_new_search_starts_from_nothing() {
    let mut state = searched(2, 3);
    state.apply_message(GlobalSearchMessage::Finished { is_truncated: true });
    assert_eq!(state.total_matches(), 6);
    assert!(state.is_truncated && !state.searching);

    state.query = "abc".to_string();
    assert!(state.begin_search().is_some());
    assert!(state.searching && !state.is_truncated);
    assert_eq!((state.total_matches(), state.list.row_count()), (0, 0));

    state.query.clear();
    assert!(state.begin_search().is_none());
    assert!(!state.searching);
}
