//! 把公式画成透明底的图片，正好铺满几个格子。

use super::{lay_out, Formula, PlacedFormula};
use crate::core::color::Rgb;
use crate::core::isolate::isolate;
use crate::ui::core::image::Image;
use image::{imageops, RgbaImage};
use ratex_font::{get_char_metrics, katex_ttf_glyph_char, FontId};
use ratex_layout::LayoutOptions;
use ratex_render::{render_to_png, RenderOptions};
use ratex_types::color::Color;
use ratex_types::display_item::{DisplayItem, DisplayList};

/// 斜体字会伸出排版框一点，四周留这么多像素。
const PAD: f32 = 2.0;
/// 公式字体的小写字母比等宽字体矮，放大这么多看起来才一样大。
const MATH_SCALE: f32 = 1.15;
/// 夹在文字里的公式，最小的字不到这么多像素就看不清了，改用字符。
const MIN_READABLE: f32 = 13.0;

/// 排好版的大小，长度以 em（一个字的大小）为单位。
#[derive(Debug, Clone, Copy)]
pub(super) struct Size {
    width: f32,
    /// 基线以上和以下。
    height: f32,
    depth: f32,
    /// 最小的字是正常大小的几倍：上标 0.7，上标的上标 0.5。
    smallest: f32,
}

/// 占几个格子，以及怎样放在里面。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub cols: u16,
    pub rows: u16,
    /// 一个 em 多少像素。
    em: f32,
    /// 公式的基线离这些格子的顶边多少像素。
    baseline: f32,
}

/// 从格子大小估计正文的字号和基线。终端不会说这两个数：等宽字体的字宽约是字号的 0.6 倍，
/// 调过行高的终端把多出来的高度上下平分。
fn text_metrics((cell_w, cell_h): (f32, f32)) -> (f32, f32) {
    let font = cell_w / 0.6;
    let (ascent, descent) = (1.02 * font, 0.30 * font);
    (font, ascent + (cell_h - ascent - descent) / 2.0)
}

fn to_f32((cell_w, cell_h): (u16, u16)) -> (f32, f32) {
    (f32::from(cell_w), f32::from(cell_h))
}

impl Size {
    pub(super) fn of(list: &DisplayList) -> Self {
        let scales = list.items.iter().filter_map(|item| match item {
            DisplayItem::GlyphPath { scale, .. } => Some(*scale as f32),
            _ => None,
        });
        Self {
            width: list.width as f32,
            height: list.height as f32,
            depth: list.depth as f32,
            smallest: scales.fold(1.0, f32::min),
        }
    }

    fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height + self.depth <= 0.0
    }

    /// 正常大小，太宽就缩小到 `max_cols` 列以内。
    pub(super) fn display(&self, cell: (u16, u16), max_cols: u16) -> Option<Placement> {
        let (cell_w, cell_h) = to_f32(cell);
        let room = f32::from(max_cols) * cell_w - 2.0 * PAD;
        if self.is_empty() || room <= 0.0 {
            return None;
        }
        let em = (text_metrics((cell_w, cell_h)).0 * MATH_SCALE).min(room / self.width);
        let height = (self.height + self.depth) * em + 2.0 * PAD;
        let rows = (height / cell_h).ceil();
        let cols = ((self.width * em + 2.0 * PAD) / cell_w).ceil() as u16;
        Some(Placement {
            cols: cols.min(max_cols),
            rows: rows as u16,
            em,
            baseline: (rows * cell_h - height) / 2.0 + PAD + self.height * em,
        })
    }

    /// 压进一行。先对齐文字的基线，放不下就上下挪，再放不下才缩小；缩得看不清时返回 `None`。
    pub(super) fn inline(&self, cell: (u16, u16)) -> Option<Placement> {
        let (cell_w, cell_h) = to_f32(cell);
        let (font, baseline) = text_metrics((cell_w, cell_h));
        if self.is_empty() {
            return None;
        }
        let em = (font * MATH_SCALE).min(cell_h / (self.height + self.depth));
        let baseline = baseline.min(cell_h - self.depth * em);
        let place = Placement {
            cols: ((self.width * em + PAD) / cell_w).ceil() as u16,
            rows: 1,
            em,
            baseline: baseline.max(self.height * em),
        };
        (self.smallest * em >= MIN_READABLE).then_some(place)
    }
}

impl PlacedFormula {
    /// 画成图片，要在后台做：第一次用到中文时要找字体。画不出来时返回 `None`。
    pub fn draw(&self, cell: (u16, u16), color: Rgb) -> Option<Image> {
        let place = self.place;
        let bitmap = isolate(|| self.formula.draw(place.em, color)).flatten()?;
        let size = (
            u32::from(place.cols) * u32::from(cell.0),
            u32::from(place.rows) * u32::from(cell.1),
        );
        let left = (i64::from(size.0) - i64::from(bitmap.width())) / 2;
        let top = place.baseline - PAD - self.formula.size.height * place.em;
        let mut canvas = RgbaImage::new(size.0, size.1);
        imageops::replace(&mut canvas, &bitmap, left, top.round() as i64);
        Some(Image::from_rgba(place.cols, place.rows, size, &canvas))
    }
}

impl Formula {
    fn draw(&self, em: f32, (r, g, b): Rgb) -> Option<RgbaImage> {
        // RaTeX 把 0 到 1 的颜色截断成字节，加半格免得少 1。
        let channel = |value: u8| (f32::from(value) + 0.5) / 255.0;
        let options = LayoutOptions {
            color: Color::rgb(channel(r), channel(g), channel(b)),
            ..LayoutOptions::default()
        };
        let list = lay_out(&self.nodes, self.source.is_display, options);
        if has_missing_glyph(&list) {
            return None;
        }
        let options = RenderOptions {
            font_size: em,
            padding: PAD,
            background_color: Color::new(0.0, 0.0, 0.0, 0.0),
            font_dir: String::new(),
            device_pixel_ratio: 1.0,
        };
        let png = render_to_png(&list, &options)
            .inspect_err(|error| tracing::warn!(error, "formula not drawn"))
            .ok()?;
        Some(image::load_from_memory(&png).ok()?.into_rgba8())
    }
}

/// 有没有哪个字这台机器上没有字体能画。RaTeX 遇到时只留一块空白，不报错，公式的意思就变了。
/// 没装中文字体的服务器上，`\text{中文}` 就是这样。
fn has_missing_glyph(list: &DisplayList) -> bool {
    // KaTeX 自带字体里有的不用查。
    let not_built_in = list.items.iter().filter_map(|item| {
        let DisplayItem::GlyphPath {
            font, char_code, ..
        } = item
        else {
            return None;
        };
        let font = FontId::parse(font)?;
        let own = u32::from(katex_ttf_glyph_char(font, *char_code));
        let has = |code: u32| get_char_metrics(font, code).is_some();
        (!has(*char_code) && !has(own)).then(|| char::from_u32(*char_code))?
    });
    let mut not_built_in = not_built_in.peekable();
    if not_built_in.peek().is_none() {
        return false;
    }
    let data = ratex_unicode_font::unicode_font_data_ref();
    let index = ratex_unicode_font::unicode_font_face_index().unwrap_or(0);
    let face = data.and_then(|data| ttf_parser::Face::parse(data.as_slice(), index).ok());
    let Some(face) = face else {
        return true;
    };
    not_built_in.any(|ch| face.glyph_index(ch).is_none())
}
