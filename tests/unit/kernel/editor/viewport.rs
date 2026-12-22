use super::*;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

/// 十行正文，第 2 行下面空出三行，屏幕高五行。
fn tab_with_gap() -> EditorTabState {
    let text = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj";
    let path = PathBuf::from("a.md");
    let mut tab = EditorTabState::from_file(TabId::new(1), path, text, &EditorConfig::default());
    tab.viewport.height = 5;
    tab.set_extra_rows(ExtraRows::from([(2, 3)]), 4);
    tab
}

/// 屏幕上的各行，写成 `行号` 或 `行号.第几个空行`。
fn shown(tab: &EditorTabState) -> String {
    let rows = tab.screen_rows(&tab.viewport);
    let row = |row: &ScreenRow| match row.part {
        0 => row.line.to_string(),
        part => format!("{}.{part}", row.line),
    };
    rows.iter().map(row).collect::<Vec<_>>().join(" ")
}

fn scroll(tab: &mut EditorTabState, rows: isize) {
    tab.viewport.follow_cursor = false;
    let top = tab.row_at(tab.viewport.top(), rows);
    tab.viewport.scroll_to(top);
    tab.keep_cursor_in_view(4);
}

#[test]
fn scrolling_goes_through_the_rows_below_a_line_one_by_one() {
    let mut tab = tab_with_gap();
    assert_eq!(shown(&tab), "0 1 2 2.1 2.2");
    scroll(&mut tab, 3);
    assert_eq!(shown(&tab), "2.1 2.2 2.3 3 4");
    scroll(&mut tab, 2);
    assert_eq!(shown(&tab), "2.3 3 4 5 6");
    scroll(&mut tab, -4);
    assert_eq!(shown(&tab), "1 2 2.1 2.2 2.3");
    scroll(&mut tab, 99);
    assert_eq!(shown(&tab), "9", "the last line can reach the top");
    scroll(&mut tab, -99);
    assert_eq!(shown(&tab), "0 1 2 2.1 2.2");
}

#[test]
fn the_view_follows_the_cursor_past_the_extra_rows() {
    let mut tab = tab_with_gap();
    let mut go = |line| {
        tab.buffer.set_cursor(line, 0);
        tab.viewport.follow_cursor = true;
        tab.keep_cursor_in_view(4);
        shown(&tab)
    };
    assert_eq!(go(2), "0 1 2 2.1 2.2", "already on screen");
    assert_eq!(go(3), "2 2.1 2.2 2.3 3");
    assert_eq!(go(4), "2.1 2.2 2.3 3 4");
    assert_eq!(go(2), "2 2.1 2.2 2.3 3");
}

#[test]
fn removing_the_rows_keeps_the_position_valid() {
    let mut tab = tab_with_gap();
    scroll(&mut tab, 4);
    assert_eq!(shown(&tab), "2.2 2.3 3 4 5");
    tab.set_extra_rows(ExtraRows::new(), 4);
    assert_eq!(shown(&tab), "2 3 4 5 6");
}
