use super::{completion_doc_area, UiRect};

#[test]
fn completion_doc_area_above_is_anchored_near_completion() {
    let screen = UiRect::new(10, 5, 80, 40);
    let popup = UiRect::new(70, 30, 10, 8);
    let cursor_y = 29;
    let side_threshold = 30;

    // Right side is too narrow, so the doc panel should be placed above/below. When placed above,
    // it should be anchored near the completion popup, not stuck to the top of the screen.
    let area = completion_doc_area(screen, popup, cursor_y, side_threshold).unwrap();
    assert_eq!(area.h, 15);
    assert_eq!(area.y, 13);
}
