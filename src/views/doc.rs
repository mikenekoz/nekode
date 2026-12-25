//! 排版好的一行文字（正文、说明、代码片段），以及怎样把它画出来。

use crate::core::text_window::{cells, Cell};
use crate::kernel::editor::{HighlightKind, HighlightSpan};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::math::PlacedFormula;
use std::ops::Range;

/// 显示出来的文字、各段的样子，以及每个字来自原文的哪里。
#[derive(Debug, Clone, Default)]
pub struct DocLine {
    pub text: String,
    /// 叠在一起时后面的盖住前面的。
    pub spans: Vec<DocSpan>,
    origins: Vec<Origin>,
    /// 画成图片的公式，以及文字里给它留的空白从哪个字节开始。
    formulas: Vec<(usize, PlacedFormula)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocSpan {
    pub range: Range<usize>,
    pub kind: DocSpanKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocSpanKind {
    Heading(u8),
    Link,
    Code,
    Bold,
    Italic,
    Strike,
    Marker,
    Quote,
    QuoteBar,
    Rule,
    Syntax(HighlightKind),
    /// 查找到的内容，`true` 是当前这一处。
    Match(bool),
    Selection,
    /// 改过的行里去掉和加上的词。
    Removed,
    Added,
    /// 写错的公式。
    Invalid,
    /// 能点，鼠标正停在上面。
    Pointed,
}

/// 从 `display` 起的文字对应原文的 `source`，一直到下一条为止。
#[derive(Debug, Clone, Copy)]
struct Origin {
    display: usize,
    source: usize,
    /// 逐字照抄的；否则是排版时加上的，整段都对应同一处。
    is_copied: bool,
}

impl DocLine {
    /// 一行代码。
    pub fn code(text: &str, highlights: &[HighlightSpan]) -> Self {
        let mut line = Self::default();
        line.copy(text, 0..text.len());
        let spans = highlights.iter().map(|span| DocSpan {
            range: span.start..span.end,
            kind: DocSpanKind::Syntax(span.kind),
        });
        line.spans.extend(spans);
        line
    }

    /// 接上原文的一段。
    pub fn copy(&mut self, source: &str, range: Range<usize>) {
        if !range.is_empty() {
            self.add_origin(range.start, true);
            self.text.push_str(&source[range]);
        }
    }

    /// 接上原文里没有的文字，点在上面等于点在原文的 `source` 处。
    pub fn decorate(&mut self, text: &str, source: usize) {
        self.add_origin(source, false);
        self.text.push_str(text);
    }

    /// 给画成图片的公式留出空白。
    pub fn formula(&mut self, formula: PlacedFormula, source: usize) {
        let blank = " ".repeat(formula.place.cols.into());
        self.formulas.push((self.text.len(), formula));
        self.decorate(&blank, source);
    }

    /// 画成图片的公式从第几列开始，是什么颜色。
    pub fn formulas<'a>(
        &'a self,
        tab_size: u8,
        theme: &'a Theme,
        base: Style,
    ) -> impl Iterator<Item = (u32, Option<Color>, &'a PlacedFormula)> {
        let mut cells = cells(&self.text, 0, tab_size);
        self.formulas.iter().filter_map(move |(byte, formula)| {
            let cell = cells.find(|cell| cell.byte == *byte)?;
            Some((cell.column, self.style_at(*byte, theme, base).fg, formula))
        })
    }

    /// 其中的一段，不再记得来自原文的哪里，也不带图片。
    pub fn slice(&self, part: Range<usize>) -> Self {
        let spans = self.spans.iter().filter_map(|span| {
            let start = span.range.start.max(part.start);
            let end = span.range.end.min(part.end);
            (start < end).then(|| DocSpan {
                range: start - part.start..end - part.start,
                kind: span.kind,
            })
        });
        Self {
            text: self.text[part.clone()].to_string(),
            spans: spans.collect(),
            ..Self::default()
        }
    }

    /// 从 `start` 到目前为止的文字都是 `kind`，垫在已有的标记下面。
    pub fn mark(&mut self, start: usize, kind: DocSpanKind) {
        if start < self.text.len() {
            let range = start..self.text.len();
            self.spans.insert(0, DocSpan { range, kind });
        }
    }

    /// 来自原文 `source` 这一段的文字都是 `kind`，盖在已有的标记上面。
    pub fn mark_source(&mut self, source: Range<usize>, kind: DocSpanKind) {
        let ends = self.origins.iter().skip(1).map(|next| next.display);
        let ends = ends.chain([self.text.len()]);
        for (part, end) in self.origins.iter().zip(ends) {
            let range = match part.is_copied {
                true => {
                    let shown = |byte: usize| part.display + byte.saturating_sub(part.source);
                    shown(source.start)..shown(source.end).min(end)
                }
                false if source.contains(&part.source) => part.display..end,
                false => continue,
            };
            if !range.is_empty() {
                self.spans.push(DocSpan { range, kind });
            }
        }
    }

    /// 原文到 `source` 为止，点在文字后面等于点在这里。
    pub fn finish(&mut self, source: usize) {
        self.add_origin(source, false);
    }

    /// 显示出来的第 `display` 个字节对应原文的哪个字节。
    pub fn source_byte(&self, display: usize) -> usize {
        let after = self.origins.partition_point(|part| part.display <= display);
        match self.origins[..after].last() {
            Some(part) if part.is_copied => part.source + display - part.display,
            Some(part) => part.source,
            None => 0,
        }
    }

    fn add_origin(&mut self, source: usize, is_copied: bool) {
        self.origins.push(Origin {
            display: self.text.len(),
            source,
            is_copied,
        });
    }

    fn style_at(&self, byte: usize, theme: &Theme, base: Style) -> Style {
        let covering = self.spans.iter().filter(|span| span.range.contains(&byte));
        covering.fold(base, |style, span| span.kind.apply(style, theme))
    }
}

impl DocSpanKind {
    fn apply(self, style: Style, theme: &Theme) -> Style {
        match self {
            Self::Heading(level) => {
                let colors = [
                    theme.md_heading1_fg,
                    theme.md_heading2_fg,
                    theme.md_heading3_fg,
                    theme.md_heading4_fg,
                    theme.md_heading5_fg,
                    theme.md_heading6_fg,
                ];
                let level = usize::from(level).clamp(1, colors.len());
                style.fg(colors[level - 1]).add_mod(Mod::BOLD)
            }
            Self::Link => style.fg(theme.md_link_fg),
            Self::Code => style.fg(theme.md_code_fg).add_mod(Mod::BOLD),
            Self::Bold => style.add_mod(Mod::BOLD),
            Self::Italic => style.add_mod(Mod::ITALIC),
            Self::Strike => style.add_mod(Mod::DIM),
            Self::Marker => style.fg(theme.md_marker_fg).add_mod(Mod::DIM),
            Self::Quote => style.fg(theme.md_blockquote_fg),
            Self::QuoteBar => style.fg(theme.md_blockquote_bar),
            Self::Rule => style.fg(theme.md_hr_fg),
            Self::Syntax(kind) => style.fg(theme.syntax_fg(kind.color_group())),
            Self::Match(true) => style.bg(theme.search_current_match_bg),
            Self::Match(false) => style.bg(theme.search_match_bg),
            Self::Removed => style.bg(theme.deleted_word_bg),
            Self::Added => style.bg(theme.added_word_bg),
            Self::Invalid => style.fg(theme.error_fg),
            Self::Pointed => style.add_mod(Mod::UNDERLINE),
            Self::Selection => Style::default()
                .bg(theme.palette_selected_bg)
                .fg(theme.palette_selected_fg),
        }
    }
}

/// 从 `area` 顶上往下，一行画一条，画不下的不画。
pub fn paint_doc_lines(
    painter: &mut Painter,
    area: Rect,
    lines: &[DocLine],
    tab_size: u8,
    theme: &Theme,
    base: Style,
) {
    for (y, line) in (area.y..area.bottom()).zip(lines) {
        let row = Rect::new(area.x, y, area.w, 1);
        paint_doc_line(painter, row, line, 0, tab_size, theme, base);
    }
}

pub fn paint_doc_line(
    painter: &mut Painter,
    area: Rect,
    line: &DocLine,
    skip: u32,
    tab_size: u8,
    theme: &Theme,
    base: Style,
) {
    paint_line(painter, area, &line.text, skip, tab_size, |cell| {
        line.style_at(cell.byte, theme, base)
    });
}

/// 在 `area` 里画一行文字，左边滚出去了 `skip` 列，`style_of` 决定每个字的样子。
/// 返回文字后面那一格的横坐标。
pub fn paint_line(
    painter: &mut Painter,
    area: Rect,
    line: &str,
    skip: u32,
    tab_size: u8,
    mut style_of: impl FnMut(&Cell<'_>) -> Style,
) -> u16 {
    // 样式相同的连在一起画。
    let mut run: Option<(u16, Range<usize>, Style)> = None;
    let flush = |run: Option<(u16, Range<usize>, Style)>, painter: &mut Painter| {
        if let Some((x, bytes, style)) = run {
            painter.text_clipped(Pos::new(x, area.y), &line[bytes], style, area);
        }
    };
    let mut end = area.x;
    for cell in cells(line, skip, tab_size).filter(|cell| cell.width > 0) {
        let left = cell.column.saturating_sub(skip);
        if left >= u32::from(area.w) {
            break;
        }
        let x = area.x + left as u16;
        end = area.x + (cell.end() - skip).min(u32::from(area.w)) as u16;
        let style = style_of(&cell);
        // Tab 和只露出一部分的宽字符没有字可画，只铺底色。
        if cell.text == "\t" || u32::from(end - x) < cell.width {
            flush(run.take(), painter);
            painter.style_rect(Rect::new(x, area.y, end - x, 1), style);
            continue;
        }
        let bytes = cell.byte..cell.byte + cell.text.len();
        match &mut run {
            Some((_, run, same)) if *same == style && run.end == bytes.start => run.end = bytes.end,
            _ => flush(run.replace((x, bytes, style)), painter),
        }
    }
    flush(run, painter);
    end
}

#[cfg(test)]
#[path = "../../tests/unit/views/doc.rs"]
mod tests;
