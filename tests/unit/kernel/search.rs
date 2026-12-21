use super::*;

/// 搜到 `files` 个文件，每个 `matches_per_file` 处匹配。
fn searched(files: usize, matches_per_file: usize) -> SearchState {
    let mut state = SearchState::default();
    state.list.set_view_height(20);
    state.set_active_search_id(1);
    for file_index in 0..files {
        let matches = (0..matches_per_file)
            .map(|line| Match::new(line * 8, line * 8 + 3, line, 0))
            .collect();
        state.apply_message(GlobalSearchMessage::FileMatches {
            search_id: 1,
            file_matches: FileMatches {
                path: PathBuf::from(format!("file_{file_index}.rs")),
                matches,
            },
        });
    }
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
fn messages_from_a_previous_search_are_ignored() {
    let mut state = searched(1, 1);
    let rows = state.list.row_count();
    let changed = state.apply_message(GlobalSearchMessage::Error {
        search_id: 0,
        message: "stale".to_string(),
    });
    assert!(!changed);
    assert_eq!(state.last_error, None);
    assert_eq!(state.list.row_count(), rows);
}
