//! 小地图：整个文件的缩略图，能显示图片的终端用真像素，其余用盲文点阵。
//!
//! 按 [`TILE_ROWS`] 行一块生成，滚动只是换着显示不同的块；视口框靠格子的底色表现，图片本身
//! 不用动。

use crate::core::color::{Rgb, SyntaxColorGroup};
use crate::kernel::editor::{highlight_lines, HighlightSpan, LanguageId, SyntaxTrees};
use crate::ui::core::geom::Rect;
use crate::ui::core::image::Image;
use ropey::Rope;
use std::collections::BTreeMap;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

/// 图占的列数。
pub const COLS: u16 = 10;
/// 一块占的行数。
pub const TILE_ROWS: usize = 32;
/// 图上画出每行代码的前多少列。
const TEXT_COLS: usize = 80;

/// 小地图画在哪，显示文件的哪一段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinimapView {
    pub area: Rect,
    /// 一格高对应几行代码。
    pub lines_per_row: usize,
    /// 图上从第几行格子开始显示；文件太长时随滚动移动。
    pub top_row: usize,
    /// 视口框在 `area` 里的行范围。
    pub slider: (u16, u16),
    /// 视口框每移动一格，正文滚动多少行（放大 1000 倍）。
    lines_per_step: usize,
}

impl MinimapView {
    pub fn new(
        area: Rect,
        lines_per_row: usize,
        total_lines: usize,
        line_offset: usize,
        viewport_lines: usize,
    ) -> Self {
        let height = area.h as usize;
        let total_rows = total_lines.div_ceil(lines_per_row);
        let slider_h = viewport_lines
            .div_ceil(lines_per_row)
            .clamp(1, height.max(1));
        let max_offset = total_lines.saturating_sub(viewport_lines).max(1);
        let line_offset = line_offset.min(total_lines);

        let hidden_rows = total_rows.saturating_sub(height);
        let progress = line_offset.min(max_offset);
        let top_row = (hidden_rows * progress + max_offset / 2) / max_offset;
        let slider_y = (line_offset / lines_per_row).saturating_sub(top_row);
        let slider_y = slider_y.min(height.saturating_sub(slider_h));
        let track = height.saturating_sub(slider_h).max(1);
        let lines_per_step = if hidden_rows == 0 {
            lines_per_row * 1000
        } else {
            max_offset * 1000 / track
        };
        Self {
            area,
            lines_per_row,
            top_row,
            slider: (slider_y as u16, slider_h as u16),
            lines_per_step,
        }
    }

    /// `area` 里第 `y` 行格子中间的那行代码。
    pub fn line_at(&self, y: u16) -> usize {
        (self.top_row + y as usize) * self.lines_per_row + self.lines_per_row / 2
    }

    pub fn is_on_slider(&self, y: u16) -> bool {
        let (start, height) = self.slider;
        (start..start + height).contains(&y)
    }

    /// 抓着视口框移动 `rows` 格，正文应该滚动多少行。
    pub fn lines_for_drag(&self, rows: isize) -> isize {
        rows * self.lines_per_step as isize / 1000
    }

    /// 要显示哪些块，以及每一块从第几行起画到哪里。
    pub fn tiles(&self) -> impl Iterator<Item = (usize, usize, Rect)> + '_ {
        let rows = self.top_row..self.top_row + self.area.h as usize;
        let last = rows.end.div_ceil(TILE_ROWS);
        (rows.start / TILE_ROWS..last).map(move |tile| {
            let tile_start = tile * TILE_ROWS;
            let start = tile_start.max(rows.start);
            let end = (tile_start + TILE_ROWS).min(rows.end);
            let y = self.area.y + (start - rows.start) as u16;
            let area = Rect::new(self.area.x, y, self.area.w, (end - start) as u16);
            (tile, start - tile_start, area)
        })
    }
}

/// 生成一块图需要的内容，可以搬到后台线程。
pub struct TileSource {
    pub rope: Rope,
    pub syntax: Option<(LanguageId, SyntaxTrees)>,
    /// 有问题的行和标记颜色，以整行着色标出。
    pub marks: BTreeMap<usize, Rgb>,
    /// 和上次提交不一样的行，在左边标一道。
    pub changes: BTreeMap<usize, Rgb>,
    pub ink: MinimapInk,
}

/// 图上用的颜色与缩进宽度。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MinimapInk {
    pub text: Rgb,
    pub syntax: [Rgb; SyntaxColorGroup::COUNT],
    pub tab_size: usize,
}

/// 盲文点阵的一格。
pub type DotCell = (char, Rgb);

#[derive(Debug)]
pub enum MinimapTile {
    Pixels(Image),
    /// 每行 [`COLS`] 格。
    Dots(Vec<DotCell>),
}

impl MinimapTile {
    /// 像素图里字的高低浓淡看得出来，一格放得下更多行。
    pub fn lines_per_row(has_pixels: bool) -> usize {
        if has_pixels {
            8
        } else {
            4
        }
    }

    pub fn looks_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Pixels(a), Self::Pixels(b)) => a.looks_like(b),
            (Self::Dots(a), Self::Dots(b)) => a == b,
            _ => false,
        }
    }

    /// 生成第 `index` 块。`cell_pixels` 是一个格子的像素大小；没有就用点阵。
    pub fn render(source: &TileSource, index: usize, cell_pixels: Option<(u16, u16)>) -> Self {
        let lines_per_row = Self::lines_per_row(cell_pixels.is_some());
        let first = index * TILE_ROWS * lines_per_row;
        let lines = sample_lines(source, first..first + TILE_ROWS * lines_per_row);
        match cell_pixels {
            Some(cell) => Self::Pixels(draw_pixels(&lines, cell)),
            None => Self::Dots(draw_dots(&lines, source.ink.text)),
        }
    }
}

/// 一行代码在图上的样子：每列的颜色和浓淡，浓度 0 是空白。
struct LineInk {
    cols: [(Rgb, u8); TEXT_COLS],
    mark: Option<Rgb>,
    change: Option<Rgb>,
}

fn sample_lines(source: &TileSource, lines: Range<usize>) -> Vec<LineInk> {
    let end = lines.end.min(source.rope.len_lines());
    let start = lines.start.min(end);
    // 只画每行开头的 TEXT_COLS 列，一列最多四个字节。
    let part = |_| 0..TEXT_COLS * 4;
    let highlights = source.syntax.as_ref();
    let highlights = highlights
        .map(|(language, trees)| highlight_lines(*language, trees, &source.rope, start..end, part));
    let spans: Vec<Vec<HighlightSpan>> = highlights.unwrap_or_default();

    let sample = |line: usize| LineInk {
        cols: sample_line(
            source.rope.line(line),
            spans.get(line - start).map_or(&[], Vec::as_slice),
            &source.ink,
        ),
        mark: source.marks.get(&line).copied(),
        change: source.changes.get(&line).copied(),
    };
    (start..end).map(sample).collect()
}

fn sample_line(
    line: ropey::RopeSlice<'_>,
    spans: &[HighlightSpan],
    ink: &MinimapInk,
) -> [(Rgb, u8); TEXT_COLS] {
    let mut cols = [(ink.text, 0); TEXT_COLS];
    let mut spans = spans.iter().peekable();
    let (mut col, mut byte) = (0, 0);
    for ch in line.chars() {
        if col >= TEXT_COLS || matches!(ch, '\n' | '\r') {
            break;
        }
        while spans.next_if(|span| span.end <= byte).is_some() {}
        let width = match ch {
            '\t' => ink.tab_size - col % ink.tab_size,
            _ => ch.width().unwrap_or(0),
        };
        let color = match spans.peek() {
            Some(span) if span.start <= byte => ink.syntax[span.kind.color_group() as usize],
            _ => ink.text,
        };
        let end = (col + width).min(TEXT_COLS);
        cols[col..end].fill((color, density(ch)));
        col = end;
        byte += ch.len_utf8();
    }
    cols
}

/// 字符越“黑”越浓，这样缩小之后还看得出单词和标点的疏密。
fn density(ch: char) -> u8 {
    match ch {
        _ if ch.is_whitespace() => 0,
        '.' | ',' | ';' | ':' | '\'' | '"' | '`' | '-' | '_' => 100,
        _ if ch.is_ascii_punctuation() => 150,
        _ if ch.is_lowercase() => 185,
        _ => 215,
    }
}

fn draw_pixels(lines: &[LineInk], (cell_w, cell_h): (u16, u16)) -> Image {
    /// 整行着色的浓度，要能看见又不盖住代码。
    const MARK_ALPHA: u8 = 90;
    let width = COLS as usize * cell_w as usize;
    let height = TILE_ROWS * cell_h as usize;
    let tile_lines = TILE_ROWS * MinimapTile::lines_per_row(true);
    let col_at = |x: usize| x * TEXT_COLS / width;
    let change_width = (cell_w as usize / 3).max(2);
    let mut pixels = vec![0; width * height * 4];

    for (i, line) in lines.iter().enumerate() {
        let (top, bottom) = (i * height / tile_lines, (i + 1) * height / tile_lines);
        for y in top..bottom {
            // 行与行之间留一条缝；上沿画淡些，像小写字母的顶。
            let strength = match (y - top, bottom - top) {
                (row, rows) if rows >= 3 && row + 1 == rows => 0,
                (0, rows) if rows >= 2 => 150,
                _ => 255,
            };
            let row = &mut pixels[y * width * 4..(y + 1) * width * 4];
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let (color, alpha) = line.cols[col_at(x)];
                let alpha = (u16::from(alpha) * strength / 255) as u8;
                let (color, alpha) = match line.mark {
                    Some(mark) => (blend(mark, color, alpha), alpha.max(MARK_ALPHA)),
                    None => (color, alpha),
                };
                let (color, alpha) = match line.change {
                    Some(change) if x < change_width => (change, 255),
                    _ => (color, alpha),
                };
                pixel.copy_from_slice(&[color.0, color.1, color.2, alpha]);
            }
        }
    }
    Image::from_rgba(
        COLS,
        TILE_ROWS as u16,
        (width as u32, height as u32),
        &pixels,
    )
}

fn blend(under: Rgb, over: Rgb, alpha: u8) -> Rgb {
    let alpha = u32::from(alpha);
    let mix = |a: u8, b: u8| ((u32::from(a) * (255 - alpha) + u32::from(b) * alpha) / 255) as u8;
    (
        mix(under.0, over.0),
        mix(under.1, over.1),
        mix(under.2, over.2),
    )
}

/// 每格 2 × 4 个点，每个点代表一行里的 4 列。
fn draw_dots(lines: &[LineInk], text: Rgb) -> Vec<DotCell> {
    /// 盲文字符里各个点的位，按先行后列排。
    const DOTS: [[u32; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
    const COLS_PER_DOT: usize = TEXT_COLS / (COLS as usize * 2);
    let lines_per_row = MinimapTile::lines_per_row(false);

    let mut cells = Vec::with_capacity(TILE_ROWS * COLS as usize);
    for row in 0..TILE_ROWS {
        let start = (row * lines_per_row).min(lines.len());
        let end = (start + lines_per_row).min(lines.len());
        let rows = &lines[start..end];
        for cell in 0..COLS as usize {
            let mut dots = 0;
            let mut colors: BTreeMap<Rgb, usize> = BTreeMap::new();
            for (line, bits) in rows.iter().zip(DOTS) {
                for (side, bit) in bits.into_iter().enumerate() {
                    let from = (cell * 2 + side) * COLS_PER_DOT;
                    let inked = line.cols[from..from + COLS_PER_DOT].iter();
                    let inked: Vec<Rgb> = inked.filter(|c| c.1 > 0).map(|c| c.0).collect();
                    if inked.len() * 2 >= COLS_PER_DOT {
                        dots |= bit;
                    }
                    for color in inked {
                        *colors.entry(color).or_default() += 1;
                    }
                }
            }
            let change = rows.iter().find_map(|line| line.change);
            if let Some(change) = change.filter(|_| cell == 0) {
                cells.push(('▎', change));
                continue;
            }
            let mark = rows.iter().find_map(|line| line.mark);
            let common = colors.into_iter().max_by_key(|(_, count)| *count);
            let color = mark.or(common.map(|(color, _)| color)).unwrap_or(text);
            cells.push((char::from_u32(0x2800 + dots).unwrap_or(' '), color));
        }
    }
    cells
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/minimap.rs"]
mod tests;
