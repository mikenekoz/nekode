//! Rendering backends.
//!
//! Stage 1 keeps only a ratatui backend, but the trait helps isolate the rest
//! of the codebase from `ratatui` types.

use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::image::Image;
use crate::ui::core::painter::PaintCmd;

pub trait Backend {
    fn draw(&mut self, area: Rect, cmds: &[PaintCmd]);

    fn set_cursor(&mut self, pos: Option<Pos>);

    /// 一个格子有多少像素（宽、高）；不能显示图片时为 `None`。
    fn cell_pixels(&self) -> Option<(u16, u16)> {
        None
    }

    /// 从图片的第 `first_row` 行起画进 `area`。透明处透出那些格子现在的底色。
    fn draw_image(&mut self, _area: Rect, _image: &Image, _first_row: u16) {}
}

mod cell_writer;
mod graphics;

// The concrete terminal backend lives in `ratatui.rs`, but we keep the module name generic so the
// rest of the codebase does not need to mention ratatui.
#[path = "ratatui.rs"]
pub mod terminal;
pub mod test;
