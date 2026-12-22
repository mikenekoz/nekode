use super::*;
use crate::ui::core::painter::Painter;

/// 比屏幕大。
const AREA: Rect = Rect {
    x: 0,
    y: 0,
    w: 10,
    h: 10,
};

/// 在 `w` 列、`h` 行的屏幕上画，返回画出来的样子。
fn draw(w: u16, h: u16, paint: impl FnOnce(&mut Painter)) -> TestBackend {
    let mut painter = Painter::new();
    paint(&mut painter);
    let mut backend = TestBackend::new(w, h);
    backend.draw(Rect::new(0, 0, w, h), painter.cmds());
    backend
}

fn row(backend: &TestBackend, y: u16) -> Vec<String> {
    let cells = (0..).map_while(|x| backend.buffer().cell(x, y));
    cells.map(|cell| cell.symbol).collect()
}

#[test]
fn wide_characters_are_drawn_only_when_they_fit() {
    let shown = |w: u16| {
        let screen = Rect::new(0, 0, w, 1);
        let backend = draw(w, 1, |painter| {
            painter.text_clipped(Pos::new(0, 0), "👍", Style::default(), screen);
        });
        row(&backend, 0)
    };
    assert_eq!(shown(1), [" "]);
    assert_eq!(shown(2), ["👍", " "]);
}

#[test]
fn styles_add_up_and_filling_starts_over() {
    let (red, blue) = (Color::Indexed(1), Color::Indexed(4));
    let backend = draw(2, 2, |painter| {
        painter.text_clipped(
            Pos::new(0, 0),
            "ab",
            Style::default().add_mod(Mod::BOLD),
            AREA,
        );
        painter.style_rect(AREA, Style::default().bg(red));
        painter.text_clipped(Pos::new(1, 0), "c", Style::default().fg(blue), AREA);
    });
    assert_eq!(row(&backend, 0), ["a", "c"]);
    let cell = backend.buffer().cell(1, 0).unwrap();
    let expected = Style::default().fg(blue).bg(red).add_mod(Mod::BOLD);
    assert_eq!(cell.style, expected);

    let backend = draw(2, 2, |painter| {
        painter.text_clipped(
            Pos::new(0, 0),
            "ab",
            Style::default().add_mod(Mod::BOLD),
            AREA,
        );
        painter.fill_rect(AREA, Style::default().bg(red));
    });
    let cell = backend.buffer().cell(1, 0).unwrap();
    assert_eq!(
        (cell.symbol.as_str(), cell.style),
        (" ", Style::default().bg(red))
    );
}

#[test]
fn lines_and_control_characters_are_drawn() {
    let backend = draw(2, 3, |painter| {
        painter.vline(Pos::new(0, 0), 9, '|', Style::default());
        painter.text_clipped(Pos::new(1, 1), "\u{1b}", Style::default(), AREA);
    });
    let rows: Vec<_> = (0..3).map(|y| row(&backend, y).concat()).collect();
    assert_eq!(rows, ["| ", "|␛", "| "]);
}
