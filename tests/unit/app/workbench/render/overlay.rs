use super::*;

const SCREEN: UiRect = UiRect {
    x: 0,
    y: 0,
    w: 140,
    h: 40,
};

#[test]
fn height_follows_content_and_top_edge_stays_put() {
    let layout = |rows| overlay_layout(OverlayKind::Problems, SCREEN, rows, false);
    // 空列表：边框、标题、一行说明。
    assert_eq!(layout(0).popup.h, 4);
    assert_eq!(layout(5).popup.h, 8);
    assert_eq!(layout(500).popup.h, 28);
    assert_eq!(layout(0).popup.y, layout(500).popup.y);
    assert_eq!(layout(500).list.h, 25);
}

#[test]
fn search_does_not_shrink_while_typing() {
    let layout = |rows, keep_full| overlay_layout(OverlayKind::Search, SCREEN, rows, keep_full);
    assert_eq!(layout(0, false).popup.h, 5);
    assert_eq!(layout(0, true).popup, layout(30, true).popup);
}

#[test]
fn preview_only_when_there_is_room_and_something_to_show() {
    let layout = |kind, area, rows| overlay_layout(kind, area, rows, false);
    let wide = layout(OverlayKind::Search, SCREEN, 3);
    let preview = wide.preview.expect("wide screen has a preview");
    assert!(wide.list.right() < preview.x);
    assert_eq!(preview.right(), wide.content.right());

    let narrow = UiRect::new(0, 0, 80, 24);
    assert_eq!(layout(OverlayKind::Search, narrow, 3).preview, None);
    assert_eq!(layout(OverlayKind::Search, SCREEN, 0).preview, None);
    assert_eq!(layout(OverlayKind::Problems, SCREEN, 3).preview, None);
}

#[test]
fn every_part_stays_inside_the_popup_on_any_screen_size() {
    for kind in [
        OverlayKind::Search,
        OverlayKind::Problems,
        OverlayKind::Locations,
    ] {
        for (w, h) in [(0, 0), (1, 1), (5, 3), (20, 6), (60, 10), (300, 90)] {
            for rows in [0, 1, 7, 1000] {
                for keep_full in [false, true] {
                    let area = UiRect::new(3, 2, w, h);
                    let layout = overlay_layout(kind, area, rows, keep_full);
                    assert_eq!(layout.popup.intersect(area), layout.popup);
                    for part in [Some(layout.list), layout.preview].into_iter().flatten() {
                        assert!(
                            part.is_empty() || part.intersect(layout.popup) == part,
                            "{kind:?} {w}x{h} rows={rows}: {part:?} outside {:?}",
                            layout.popup
                        );
                    }
                }
            }
        }
    }
}
