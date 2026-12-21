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
