use super::*;

#[test]
fn a_long_search_leaves_exactly_enough_room_for_the_rest() {
    let mut state = SearchBarState::default();
    state.query.pattern = "搜索 a long piece of text ".repeat(5);
    let row = Rect::new(3, 0, 60, 1);
    for cursor in [0, "搜索 a".len(), state.query.pattern.len()] {
        state.cursor_pos = cursor;
        let find = FindRow::new(row, &state);
        let end = find.nav_x + NAV_BUTTONS.width() as u16;
        // 宽的字放不下时会空出一列。
        assert!((row.right() - 1..=row.right()).contains(&end), "{end}");
        assert!((find.text_x..=find.switches_x).contains(&find.cursor_x));
        assert_eq!(find.cursor_x == find.text_x, cursor == 0);
    }
    // 窄得什么都放不下时也不出错，光标跟在标题后面。
    let find = FindRow::new(Rect::new(3, 0, 5, 1), &state);
    assert_eq!((find.text, find.cursor_x), ("", find.text_x));
}
