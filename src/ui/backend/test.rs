//! Headless backend for tests and benchmarks.

use crate::ui::backend::cell_writer::UNDERCURL;
use crate::ui::backend::terminal::paint;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::PaintCmd;
use crate::ui::core::style::{Color, Mod, Style};
use ratatui::buffer::Buffer;
use ratatui::style::{Color as RColor, Modifier as RModifier};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub symbol: String,
    /// 没有指定过的颜色是 `None`。
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestBuffer(Buffer);

impl TestBuffer {
    pub fn area(&self) -> Rect {
        self.0.area.into()
    }

    pub fn cell(&self, x: u16, y: u16) -> Option<Cell> {
        let cell = self.0.cell((x, y))?;
        Some(Cell {
            symbol: cell.symbol().to_string(),
            style: Style {
                fg: shown_color(cell.fg),
                bg: shown_color(cell.bg),
                underline: shown_color(cell.underline_color),
                mods: shown_mods(cell.modifier),
            },
        })
    }
}

fn shown_color(color: RColor) -> Option<Color> {
    match color {
        RColor::Rgb(r, g, b) => Some(Color::Rgb(r, g, b)),
        RColor::Indexed(index) => Some(Color::Indexed(index)),
        _ => None,
    }
}

fn shown_mods(mods: RModifier) -> Mod {
    let known = [
        (RModifier::BOLD, Mod::BOLD),
        (RModifier::DIM, Mod::DIM),
        (RModifier::ITALIC, Mod::ITALIC),
        (RModifier::UNDERLINED, Mod::UNDERLINE),
        (UNDERCURL, Mod::UNDERCURL),
        (RModifier::REVERSED, Mod::REVERSE),
    ];
    let shown = known
        .into_iter()
        .filter(|(theirs, _)| mods.contains(*theirs));
    shown.fold(Mod::default(), |mods, (_, ours)| mods | ours)
}

#[derive(Debug)]
pub struct TestBackend {
    buf: TestBuffer,
    cursor: Option<Pos>,
}

impl TestBackend {
    pub fn new(width: u16, height: u16) -> Self {
        let area = Rect::new(0, 0, width, height);
        Self {
            buf: TestBuffer(Buffer::empty(area.into())),
            cursor: None,
        }
    }

    pub fn buffer(&self) -> &TestBuffer {
        &self.buf
    }

    pub fn cursor(&self) -> Option<Pos> {
        self.cursor
    }
}

impl Backend for TestBackend {
    fn draw(&mut self, _area: Rect, cmds: &[PaintCmd]) {
        paint(&mut self.buf.0, cmds);
    }

    fn set_cursor(&mut self, pos: Option<Pos>) {
        self.cursor = pos;
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/backend/test.rs"]
mod tests;
