use super::*;

const SCREEN: Rect = Rect {
    x: 0,
    y: 0,
    w: 80,
    h: 30,
};

#[test]
fn a_popup_goes_below_the_cursor_unless_it_does_not_fit() {
    let place = |cursor, size, above| {
        let area = beside_cursor(SCREEN, cursor, size, above);
        (area.x, area.y, area.w, area.h)
    };
    assert_eq!(place((10, 5), (20, 4), false), (10, 6, 20, 4));
    assert_eq!(place((10, 5), (20, 4), true), (10, 1, 20, 4));
    assert_eq!(place((10, 27), (20, 4), false), (10, 23, 20, 4));
    assert_eq!(place((10, 2), (20, 4), true), (10, 3, 20, 4));
    // 靠右时往左挪，太宽时占满。
    assert_eq!(place((70, 5), (20, 4), false), (60, 6, 20, 4));
    assert_eq!(place((70, 5), (200, 4), false), (0, 6, 80, 4));
    // 两边都放不下，用宽敞的一边。
    assert_eq!(place((0, 10), (20, 25), false), (0, 11, 20, 19));
    assert_eq!(place((0, 20), (20, 25), false), (0, 0, 20, 20));
}

#[test]
fn completion_docs_cover_neither_the_list_nor_the_cursor() {
    // 列表在光标下面。
    let list = Rect::new(10, 6, 20, 3);
    assert_eq!(
        doc_beside(SCREEN, list, 5, (30, 9)),
        Rect::new(30, 6, 30, 9)
    );
    assert_eq!(
        doc_above_or_below(SCREEN, list, 5, (30, 9)),
        Rect::new(10, 10, 30, 9)
    );
    // 列表在光标上面。
    let list = Rect::new(60, 22, 20, 3);
    assert_eq!(
        doc_beside(SCREEN, list, 25, (30, 9)),
        Rect::new(80, 16, 30, 9)
    );
    assert_eq!(
        doc_above_or_below(SCREEN, list, 25, (30, 9)),
        Rect::new(50, 12, 30, 9)
    );
}
