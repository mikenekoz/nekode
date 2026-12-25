use super::*;

#[test]
fn popup_scrolls_to_the_last_line_and_no_further() {
    let mut viewport = PopupViewport::default();
    let area = Rect::new(2, 3, 20, 5);

    // 没显示过就不能滚动，内容晚到时应从头显示。
    viewport.scroll_by(3);
    assert_eq!(viewport.show(area, 5, 7), 0);

    viewport.scroll_by(100);
    assert_eq!(viewport.show(area, 5, 7), 2);
    viewport.scroll_by(-1);
    assert_eq!(viewport.show(area, 5, 7), 1);

    // 内容变短后收回到有效范围。
    assert_eq!(viewport.show(area, 5, 4), 0);

    assert!(viewport.contains(2, 3) && !viewport.contains(2, 8));
    viewport.hide();
    assert!(!viewport.contains(2, 3));
}

#[test]
fn distance_to_a_popup_counts_a_row_as_two_columns() {
    let mut viewport = PopupViewport::default();
    assert_eq!(viewport.distance((0, 0)), None);
    viewport.show(Rect::new(10, 5, 20, 4), 2, 2);
    for (at, distance) in [
        ((10, 5), 0),
        ((29, 8), 0),
        ((15, 4), 2),
        ((15, 9), 2),
        ((9, 5), 1),
        ((30, 5), 1),
        ((4, 4), 6),
        ((33, 14), 12),
    ] {
        assert_eq!(viewport.distance(at), Some(distance), "{at:?}");
    }
}

#[test]
fn the_scrollbar_shows_and_sets_where_a_popup_is() {
    let mut viewport = PopupViewport::default();
    // 能看到 10 行。
    let area = Rect::new(10, 5, 20, 12);
    viewport.show(area, 10, 10);
    assert_eq!(viewport.scrollbar(), None);
    viewport.show(area, 10, 40);
    assert_eq!(viewport.scrollbar(), Some((29, 6..16, 6..8)));
    assert!(viewport.is_on_scrollbar((29, 15)) && !viewport.is_on_scrollbar((28, 15)));
    assert!(!viewport.is_on_scrollbar((29, 5)));

    viewport.drag_scrollbar(15);
    assert_eq!(viewport.offset, 30);
    assert_eq!(viewport.scrollbar(), Some((29, 6..16, 14..16)));
    viewport.drag_scrollbar(0);
    assert_eq!(viewport.offset, 0);
    viewport.drag_scrollbar(99);
    assert_eq!(viewport.offset, 30);
}

#[test]
fn going_back_returns_to_where_that_level_was_scrolled() {
    let mut popup = HoverPopupRenderState::default();
    let scroll = |popup: &mut HoverPopupRenderState, lines| {
        popup.viewport.show(Rect::new(0, 0, 20, 12), 10, 100);
        popup.viewport.scroll_by(lines);
        popup.viewport.offset
    };
    assert_eq!(scroll(&mut popup, 12), 12);
    popup.change_level(0, 1);
    assert_eq!(scroll(&mut popup, 5), 5);
    popup.change_level(1, 2);
    assert_eq!(scroll(&mut popup, 7), 7);
    popup.change_level(2, 1);
    assert_eq!(scroll(&mut popup, 0), 5);
    popup.change_level(1, 2);
    assert_eq!(scroll(&mut popup, 0), 0);
    popup.change_level(2, 0);
    assert_eq!(scroll(&mut popup, 0), 12);
    popup.hide();
    assert_eq!(scroll(&mut popup, 0), 0);
}
