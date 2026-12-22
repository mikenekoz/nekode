use super::*;
use crate::ui::backend::test::TestBackend;
use crate::ui::core::geom::Pos;

#[test]
fn popups_cast_a_shadow_that_keeps_the_text_below() {
    let text = Pos::new(0, 3);
    let screen = Rect::new(0, 0, 12, 6);
    let theme = Theme {
        shadow_bg: Color::Rgb(1, 2, 3),
        ..Theme::default()
    };
    let mut painter = Painter::new();
    painter.text_clipped(text, "abcdefghijkl", UiStyle::default(), screen);
    paint_popup(&mut painter, &theme, Rect::new(2, 1, 4, 2));
    let mut backend = TestBackend::new(screen.w, screen.h);
    backend.draw(screen, painter.cmds());

    let is_shaded = |x, y| {
        let cell = backend.buffer().cell(x, y).unwrap();
        cell.style.bg == Some(theme.shadow_bg)
    };
    let shaded: Vec<String> = (0..screen.h)
        .map(|y| {
            let mark = |x| if is_shaded(x, y) { '#' } else { '.' };
            (0..screen.w).map(mark).collect()
        })
        .collect();
    assert_eq!(
        shaded,
        [
            "............",
            "............",
            "......##....",
            "....####....",
            "............",
            "............",
        ]
    );
    assert_eq!(backend.buffer().cell(4, 3).unwrap().symbol, "e");
}
