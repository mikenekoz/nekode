//! 把图片缩放到一块格子里，能显示图片的终端用真像素，其余用上下各半格的色块。

use crate::core::color::Rgb;
use crate::ui::core::image::Image;
use image::imageops::{overlay, FilterType};
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};

/// 传给终端的像素上限。再大肉眼看不出区别，只会拖慢显示。
const MAX_PIXELS: f64 = 2_000_000.0;
/// 小图最多放大到几倍。
const MAX_ENLARGE: f64 = 2.0;
/// 不知道格子的像素大小时，按这个比例算图片该占几行几列。
const TYPICAL_CELL: (u16, u16) = (10, 20);

/// 缩放好、可以直接画的图片。
#[derive(Debug)]
pub struct Picture {
    /// 原图的宽和高。
    pub size: (u32, u32),
    pub cols: u16,
    pub rows: u16,
    pub drawing: PictureDrawing,
}

#[derive(Debug)]
pub enum PictureDrawing {
    Pixels(Image),
    /// 逐行排列的格子，每格是上半和下半的颜色；`None` 是透明。
    Blocks(Vec<[Option<Rgb>; 2]>),
}

/// 宽高是 `size` 的图片等比缩放到 `space`（列数、行数）以内：缩放几倍，占几列几行。
fn fit(size: (u32, u32), space: (u16, u16), cell: (f64, f64)) -> (f64, u16, u16) {
    let (width, height) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let (max_cols, max_rows) = (space.0.max(1), space.1.max(1));
    let scale = (f64::from(max_cols) * cell.0 / width)
        .min(f64::from(max_rows) * cell.1 / height)
        .min(MAX_ENLARGE);
    let cols = ((width * scale / cell.0).ceil() as u16).clamp(1, max_cols);
    let rows = ((height * scale / cell.1).ceil() as u16).clamp(1, max_rows);
    (scale, cols, rows)
}

fn cell_size(cell_pixels: Option<(u16, u16)>) -> (f64, f64) {
    let (width, height) = cell_pixels.unwrap_or(TYPICAL_CELL);
    (f64::from(width), f64::from(height))
}

impl Picture {
    /// 宽高是 `size` 的图片放进 `space` 以内，要占几列几行。
    pub fn cells(
        size: (u32, u32),
        space: (u16, u16),
        cell_pixels: Option<(u16, u16)>,
    ) -> (u16, u16) {
        let (_, cols, rows) = fit(size, space, cell_size(cell_pixels));
        (cols, rows)
    }

    /// 等比缩放到 `space`（列数、行数）以内。
    pub fn fit(source: &DynamicImage, space: (u16, u16), cell_pixels: Option<(u16, u16)>) -> Self {
        let size = source.dimensions();
        let (cell_w, cell_h) = cell_size(cell_pixels);
        let (scale, cols, rows) = fit(size, space, (cell_w, cell_h));
        let (width, height) = (f64::from(size.0), f64::from(size.1));

        // 画布正好铺满这些格子，图片居中，四周透明。
        let grid = (f64::from(cols) * cell_w, f64::from(rows) * cell_h);
        let (reduce_x, reduce_y) = match cell_pixels {
            Some(_) => {
                let reduce = (MAX_PIXELS / (grid.0 * grid.1)).sqrt().min(1.0);
                (reduce, reduce)
            }
            None => (1.0 / cell_w, 2.0 / cell_h),
        };
        let pixels = |length: f64| (length.round() as u32).max(1);
        let canvas = (pixels(grid.0 * reduce_x), pixels(grid.1 * reduce_y));
        let scaled = source.resize_exact(
            pixels(width * scale * reduce_x).min(canvas.0),
            pixels(height * scale * reduce_y).min(canvas.1),
            FilterType::Triangle,
        );
        let mut pixels = RgbaImage::new(canvas.0, canvas.1);
        let left = i64::from(canvas.0 - scaled.width()) / 2;
        let top = i64::from(canvas.1 - scaled.height()) / 2;
        overlay(&mut pixels, &scaled.to_rgba8(), left, top);

        let drawing = match cell_pixels {
            Some(_) => PictureDrawing::Pixels(Image::from_rgba(cols, rows, canvas, &pixels)),
            None => PictureDrawing::Blocks(half_blocks(&pixels)),
        };
        Self {
            size,
            cols,
            rows,
            drawing,
        }
    }
}

fn half_blocks(pixels: &RgbaImage) -> Vec<[Option<Rgb>; 2]> {
    // 格子只有画和不画两种，半透明的按过半算。
    let color = |&Rgba([r, g, b, alpha]): &Rgba<u8>| (alpha >= 128).then_some((r, g, b));
    let mut cells = Vec::new();
    for top in (0..pixels.height()).step_by(2) {
        for x in 0..pixels.width() {
            let bottom = pixels.get_pixel_checked(x, top + 1);
            cells.push([color(pixels.get_pixel(x, top)), bottom.and_then(color)]);
        }
    }
    cells
}

#[cfg(test)]
#[path = "../../tests/unit/views/picture.rs"]
mod tests;
