//! 把变化的单元格写成终端序列。
//!
//! ratatui 自带的实现写不出波浪下划线，所以自己做这一步；清屏、光标、尺寸仍交给它。

use ratatui::backend::{Backend, ClearType, CrosstermBackend, IntoCrossterm, WindowSize};
use ratatui::buffer::Cell;
use ratatui::crossterm::cursor::MoveTo;
use ratatui::crossterm::queue;
use ratatui::crossterm::style::{
    Attribute, Colors, Print, SetAttribute, SetColors, SetUnderlineColor,
};
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier};
use std::io::{self, Write};

/// 单元格上的波浪线标记。ratatui 没有对应的属性，借用界面上从不使用的慢闪烁。
pub(super) const UNDERCURL: Modifier = Modifier::SLOW_BLINK;

const ATTRIBUTES: [(Modifier, Attribute); 5] = [
    (Modifier::BOLD, Attribute::Bold),
    (Modifier::DIM, Attribute::Dim),
    (Modifier::ITALIC, Attribute::Italic),
    (Modifier::UNDERLINED, Attribute::Underlined),
    (Modifier::REVERSED, Attribute::Reverse),
];

pub(super) struct CellWriter<W: Write> {
    inner: CrosstermBackend<W>,
    /// 终端认识波浪线和带颜色的下划线；否则画成普通下划线。
    styled_underline: bool,
}

impl<W: Write> CellWriter<W> {
    pub(super) fn new(out: W, styled_underline: bool) -> Self {
        Self {
            inner: CrosstermBackend::new(out),
            styled_underline,
        }
    }

    fn write_modifier(&mut self, modifier: Modifier) -> io::Result<()> {
        queue!(self.inner, SetAttribute(Attribute::Reset))?;
        for (flag, attribute) in ATTRIBUTES {
            if modifier.contains(flag) {
                queue!(self.inner, SetAttribute(attribute))?;
            }
        }
        if modifier.contains(UNDERCURL) {
            let attribute = if self.styled_underline {
                Attribute::Undercurled
            } else {
                Attribute::Underlined
            };
            queue!(self.inner, SetAttribute(attribute))?;
        }
        Ok(())
    }
}

impl<W: Write> Backend for CellWriter<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        const DEFAULT_COLORS: (Color, Color, Color) = (Color::Reset, Color::Reset, Color::Reset);
        let mut modifier = Modifier::empty();
        let mut colors = DEFAULT_COLORS;
        let mut next = None;
        for (x, y, cell) in content {
            if next != Some((x, y)) {
                queue!(self.inner, MoveTo(x, y))?;
            }
            next = Some((x + 1, y));

            if cell.modifier != modifier {
                // 复位会连颜色一起清掉，后面重新设置。
                self.write_modifier(cell.modifier)?;
                modifier = cell.modifier;
                colors = DEFAULT_COLORS;
            }
            if (cell.fg, cell.bg) != (colors.0, colors.1) {
                let pair = Colors::new(cell.fg.into_crossterm(), cell.bg.into_crossterm());
                queue!(self.inner, SetColors(pair))?;
            }
            if self.styled_underline && cell.underline_color != colors.2 {
                let color = cell.underline_color.into_crossterm();
                queue!(self.inner, SetUnderlineColor(color))?;
            }
            colors = (cell.fg, cell.bg, cell.underline_color);
            queue!(self.inner, Print(cell.symbol()))?;
        }
        queue!(self.inner, SetAttribute(Attribute::Reset))
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.inner.clear_region(clear_type)
    }

    fn size(&self) -> io::Result<Size> {
        self.inner.size()
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> io::Result<()> {
        Backend::flush(&mut self.inner)
    }
}
