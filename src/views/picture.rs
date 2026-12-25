//! 把图片缩放到一块格子里，能显示图片的终端用真像素，其余用上下各半格的色块。

use super::pixel_art::{cut_out, pixelate};
use crate::core::color::Rgb;
use crate::ui::core::image::{Image, MAX_CELLS};
use image::imageops::{overlay, FilterType};
use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use std::iter::repeat_n;

/// 传给终端的像素上限。再大肉眼看不出区别，只会拖慢显示。
const MAX_PIXELS: f64 = 2_000_000.0;
/// 小图最多放大到几倍。
const MAX_ENLARGE: f64 = 2.0;
/// 像素画从上到下大约这么多个大像素：再多就看不出是像素画，再少看不清眼睛。
const ART_HEIGHT: f64 = 170.0;
/// 像素画最多用几种颜色。
const ART_COLORS: usize = 48;
/// 像素画的画法改了就加一，存下来的旧图才会作废。
pub const ART_VERSION: u32 = 5;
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
fn fit(size: (u32, u32), space: (u16, u16), cell_pixels: Option<(u16, u16)>) -> (f64, u16, u16) {
    let cell = cell_size(cell_pixels);
    // 画成色块时没有这个限制。
    let limit = cell_pixels.map_or(u16::MAX, |_| MAX_CELLS);
    let (width, height) = (f64::from(size.0.max(1)), f64::from(size.1.max(1)));
    let (max_cols, max_rows) = (space.0.clamp(1, limit), space.1.clamp(1, limit));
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
        let (_, cols, rows) = fit(size, space, cell_pixels);
        (cols, rows)
    }

    /// 等比缩放到 `space`（列数、行数）以内。
    pub fn fit(source: &DynamicImage, space: (u16, u16), cell_pixels: Option<(u16, u16)>) -> Self {
        let size = source.dimensions();
        let (cell_w, cell_h) = cell_size(cell_pixels);
        let (scale, cols, rows) = fit(size, space, cell_pixels);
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

    /// 把 [`pixel_art`] 画的像素画放进同样的 `space`。图案靠右下角，贴着窗口边缘放时，
    /// 被原图边缘截断的地方看着就自然。
    pub fn from_pixel_art(
        art: &RgbaImage,
        space: (u16, u16),
        cell_pixels: Option<(u16, u16)>,
    ) -> Self {
        let (cell_w, cell_h) = cell_size(cell_pixels);
        let dot = match cell_pixels {
            // 画的时候格数是向下取整的，反过来取整就是当时的边长。
            Some(_) => fit_scale(art.dimensions(), space, cell_pixels)
                .floor()
                .max(1.0),
            None => cell_h / 2.0,
        };
        let (width, height) = (f64::from(art.width()) * dot, f64::from(art.height()) * dot);
        let cols = ((width / cell_w).ceil() as u16).clamp(1, space.0.max(1));
        let rows = ((height / cell_h).ceil() as u16).clamp(1, space.1.max(1));
        let (canvas, dot) = match cell_pixels {
            Some((w, h)) => (
                (
                    u32::from(cols) * u32::from(w),
                    u32::from(rows) * u32::from(h),
                ),
                dot as u32,
            ),
            None => ((u32::from(cols), u32::from(rows) * 2), 1),
        };
        let pixels = enlarge(art, dot, canvas);
        let drawing = match cell_pixels {
            Some(_) => PictureDrawing::Pixels(Image::from_rgba(cols, rows, canvas, &pixels)),
            None => PictureDrawing::Blocks(half_blocks(&pixels)),
        };
        Self {
            size: art.dimensions(),
            cols,
            rows,
            drawing,
        }
    }
}

/// 宽高是 `size` 的图片等比放大到占满 `space`（列数、行数），要放大几倍。
fn fit_scale(size: (u32, u32), space: (u16, u16), cell_pixels: Option<(u16, u16)>) -> f64 {
    let (cell_w, cell_h) = cell_size(cell_pixels);
    let (max_w, max_h) = (f64::from(space.0) * cell_w, f64::from(space.1) * cell_h);
    (max_w / f64::from(size.0)).min(max_h / f64::from(size.1))
}

/// 抠掉背景，画成放大后能占满 `space`（列数、行数）的像素画，每个大像素只占一个像素。
pub fn pixel_art(
    source: DynamicImage,
    space: (u16, u16),
    cell_pixels: Option<(u16, u16)>,
) -> RgbaImage {
    let source = cut_out(source.into_rgba8());
    let size = source.dimensions();
    let scale = fit_scale(size, space, cell_pixels);
    // 大像素的边长。按图片实际显示的高度算：窗口窄时图片占不满高度，按窗口算会太粗。
    let dot = match cell_pixels {
        Some(_) => (f64::from(size.1) * scale / ART_HEIGHT).round().max(1.0),
        None => cell_size(None).1 / 2.0,
    };
    let dots = |length: u32| ((f64::from(length) * scale / dot) as u32).max(1);
    pixelate(&source, (dots(size.0), dots(size.1)), ART_COLORS)
}

/// 每个像素放大成边长 `dot` 的方块，从 `canvas` 的右下角往回铺。
fn enlarge(art: &RgbaImage, dot: u32, canvas: (u32, u32)) -> RgbaImage {
    let mut pixels = RgbaImage::new(canvas.0, canvas.1);
    let dot = dot as usize;
    let lines = art.rows().rev().flat_map(|line| repeat_n(line, dot));
    for (to, from) in pixels.rows_mut().rev().zip(lines) {
        let colors = from.rev().flat_map(|color| repeat_n(color, dot));
        to.rev().zip(colors).for_each(|(to, from)| *to = *from);
    }
    pixels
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
