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
