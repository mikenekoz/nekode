//! 悬浮窗的排版：写法、注释、用到的类型、用在哪里，各段之间隔一条线。

use super::doc::{DocLine, DocSpan, DocSpanKind};
use super::markdown::lay_out_markdown;
use crate::core::text_window::{cells, column_of, truncate_to_width, wrap_ranges};
use crate::kernel::editor::{find_word, CodeLine, HighlightKind};
use crate::kernel::state::HoverPopupState;
use crate::kernel::symbol_card::{SymbolCard, TypeNote, UsageRow, Usages};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

const MAX_TYPES: usize = 6;
/// 只写一句话的类型，注释最多占几行，想细看可以点进去。
const MAX_NOTE_LINES: usize = 2;
/// 列出一种类型里有什么，最多这么多行，点进去才是全部；不然“用在哪里”要滚很久才看得到。
const MAX_MEMBER_LINES: usize = 16;
/// 最多列出几种，再多的只写一句话。
const MAX_LISTED_TYPES: usize = 3;
const INDENT: &str = "    ";
const CRUMB: &str = " › ";

/// 点一下悬浮窗里的字，去哪里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoverLink {
    /// 看另一个类型、另一个函数：名字写在 `path` 里的第 `at` 个字符处。
    Symbol {
        name: String,
        path: PathBuf,
        at: usize,
    },
    /// 退回到点过来的第几层。
    Back(usize),
}

/// 排好的一行，和其中能点的各段字节。
#[derive(Debug, Clone, Default)]
struct HoverLine {
    doc: DocLine,
    links: Vec<(Range<usize>, HoverLink)>,
}

#[derive(Debug, Default)]
pub struct HoverText {
    pub lines: Vec<DocLine>,
    pub width: u16,
    /// 和 `lines` 一一对应。
    links: Vec<Vec<(Range<usize>, HoverLink)>>,
    tab_size: u8,
}

impl HoverText {
    /// 第 `row` 行第 `column` 列能点的话，点了去哪里，以及是哪几个字节。
    pub fn link_at(&self, row: usize, column: u32) -> Option<(&HoverLink, Range<usize>)> {
        let line = self.lines.get(row)?;
        let mut cells = cells(&line.text, 0, self.tab_size);
        let cell = cells.find(|cell| (cell.column..cell.end()).contains(&column))?;
        let mut links = self.links.get(row)?.iter();
        let (range, link) = links.find(|(range, _)| range.contains(&cell.byte))?;
        Some((link, range.clone()))
    }
}

/// 内容和宽度没变就不用重新排。
#[derive(Debug, Default)]
pub struct HoverTextCache {
    key: Option<(HoverPopupState, u16, u8)>,
    text: Arc<HoverText>,
}

impl HoverTextCache {
    /// 每行不超过 `max_width` 列。
    pub fn get(&mut self, hover: &HoverPopupState, max_width: u16, tab_size: u8) -> Arc<HoverText> {
        let is_same = |(old, width, tab): &(HoverPopupState, u16, u8)| {
            old == hover && (*width, *tab) == (max_width, tab_size)
        };
        if !self.key.as_ref().is_some_and(is_same) {
            self.key = Some((hover.clone(), max_width, tab_size));
            self.text = Arc::new(lay_out(hover, max_width, tab_size));
        }
        Arc::clone(&self.text)
    }

    /// 上一次排好的。
    pub fn last(&self) -> &HoverText {
        &self.text
    }
}

fn lay_out(hover: &HoverPopupState, max_width: u16, tab_size: u8) -> HoverText {
    let layout = Layout {
        max_width: max_width.max(1).into(),
        tab_size,
    };
    let markdown = |text: &Option<String>| layout.markdown(text.as_deref().unwrap_or_default());
    let mut sections = vec![layout.crumbs(hover)];
    // 第几段的第一行右边写定义在哪里。
    let mut place = None;
    match &hover.card {
        None => sections.push(markdown(&hover.display_text())),
        Some(card) => {
            sections.push(markdown(&hover.problems));
            place = Some((sections.len(), &card.place));
            sections.push(layout.head(card, hover));
            sections.push(layout.types(card, hover.types.values().flatten()));
            sections.push(markdown(&hover.implementation));
            let usages = hover.usages.as_ref();
            sections.push(usages.map_or(Vec::new(), |usages| layout.usages(usages)));
        }
    }

    let widest = |sections: &[Vec<HoverLine>]| {
        let widths = sections
            .iter()
            .flatten()
            .map(|line| layout.width(&line.doc));
        widths.max().unwrap_or(0).clamp(1, layout.max_width)
    };
    let mut width = widest(&sections);
    if let Some((section, place)) = place {
        let head = &mut sections[section];
        let used = head.first().map_or(0, |line| layout.width(&line.doc));
        if used > 0 && used + 2 + place.width() <= layout.max_width {
            width = width.max(used + 2 + place.width());
            let line = &mut head[0].doc;
            line.decorate(&" ".repeat(width - used - place.width()), 0);
            decorate(line, place, DocSpanKind::Marker);
        } else {
            // 放不下，在写法下面另起一行。
            let signature = hover.card.as_ref().map_or(0, |card| card.signature.len());
            let mut line = DocLine::default();
            decorate(&mut line, place, DocSpanKind::Marker);
            head.insert(signature.min(head.len()), layout.clipped(line.into()));
            width = widest(&sections);
        }
    }
    sections.retain(|section| !section.is_empty());
    let mut rule = DocLine::default();
    decorate(&mut rule, &"─".repeat(width), DocSpanKind::Rule);
    let lines = sections.join(&HoverLine::from(rule));
    let (lines, links) = lines.into_iter().map(|line| (line.doc, line.links)).unzip();
    HoverText {
        lines,
        links,
        width: width as u16,
        tab_size,
    }
}

impl HoverLine {
    /// 写着这个类型名的地方也能点。
    fn link_word(&mut self, note: &TypeNote) {
        let start = find_word(&self.doc.text, &note.name);
        if let Some((start, link)) = start.zip(link_to(note)) {
            self.links.push((start..start + note.name.len(), link));
        }
    }
}

/// 这种类型自己的说明。
fn link_to(note: &TypeNote) -> Option<HoverLink> {
    let names = note.summary.type_names.iter();
    let own = names.filter(|name| note.summary.text[name.range.clone()] == note.name);
    let own = own.min_by_key(|name| name.range.start)?;
    Some(HoverLink::Symbol {
        name: note.name.clone(),
        path: note.path.clone(),
        at: own.at,
    })
}

impl From<DocLine> for HoverLine {
    fn from(doc: DocLine) -> Self {
        let links = Vec::new();
        Self { doc, links }
    }
}

struct Layout {
    max_width: usize,
    tab_size: u8,
}

impl Layout {
    /// 一路点过来的各层，点前面的退回去。太长时只留后面几层。
    fn crumbs(&self, hover: &HoverPopupState) -> Vec<HoverLine> {
        if hover.trail.is_empty() {
            return Vec::new();
        }
        let titles: Vec<&str> = hover.trail.iter().map(|level| level.title()).collect();
        let current = hover.title();
        let width = |first: usize| {
            let titles = titles[first..].iter();
            titles
                .map(|title| title.width() + CRUMB.width())
                .sum::<usize>()
                + current.width()
                + 1
        };
        let count = titles.len();
        let first = (0..count).find(|first| width(*first) <= self.max_width);
        let first = first.unwrap_or(count);
        let mut line = HoverLine::default();
        if first > 0 {
            decorate(&mut line.doc, "…", DocSpanKind::Marker);
        }
        for (depth, title) in titles.iter().enumerate().skip(first) {
            let start = line.doc.text.len();
            decorate(&mut line.doc, title, DocSpanKind::Link);
            let range = start..line.doc.text.len();
            line.links.push((range, HoverLink::Back(depth)));
            decorate(&mut line.doc, CRUMB, DocSpanKind::Marker);
        }
        decorate(&mut line.doc, current, DocSpanKind::Bold);
        vec![self.clipped(line)]
    }

    /// 写法和注释。源码里的写法说明不了什么时，用服务器的说明。
    fn head(&self, card: &SymbolCard, hover: &HoverPopupState) -> Vec<HoverLine> {
        let comment = Some(&card.comment).filter(|comment| !comment.is_empty());
        let docs = hover.docs.as_ref().or(comment);
        let docs = docs.map_or(Vec::new(), |docs| self.markdown(docs));
        if !card.signature.is_empty() {
            let code = card.signature.iter();
            // 说的就是它自己，不用再点进去。
            let code = code.map(|line| self.code(line, &card.path, Some(&card.name)));
            // 源码里没写类型，先写上服务器推断的。
            let inferred = hover.code.as_deref().filter(|_| card.is_untyped);
            let inferred = self.markdown(inferred.unwrap_or_default());
            let mut lines: Vec<_> = inferred.into_iter().chain(code).collect();
            if card.is_untyped {
                lines = self.with_links(lines, hover);
            }
            lines.extend(docs);
            return lines;
        }
        let lines = self.markdown(hover.description.as_deref().unwrap_or_default());
        let mut lines = self.with_links(lines, hover);
        if hover.docs.is_none() {
            lines.extend(docs);
        }
        lines
    }

    /// 服务器写的说明不知道类型在哪里，和下面列出来的对上名字。
    fn with_links(&self, mut lines: Vec<HoverLine>, hover: &HoverPopupState) -> Vec<HoverLine> {
        for note in hover.types.values().flatten() {
            for line in &mut lines {
                line.link_word(note);
            }
        }
        lines
    }

    fn types<'a>(
        &self,
        card: &SymbolCard,
        notes: impl Iterator<Item = &'a TypeNote>,
    ) -> Vec<HoverLine> {
        let mut seen: Vec<&str> = Vec::new();
        let mut lines: Vec<HoverLine> = Vec::new();
        let mut listed = 0;
        let mut was_long = false;
        for note in notes {
            let shows_members =
                !card.is_function && !note.members.is_empty() && listed < MAX_LISTED_TYPES;
            // 函数只写一句话，光有名字的就不写了。
            let says_nothing = !note.members.is_empty() && note.comment.is_empty();
            if seen.len() == MAX_TYPES
                || seen.contains(&note.name.as_str())
                || (!shows_members && says_nothing)
            {
                continue;
            }
            seen.push(&note.name);
            if !lines.is_empty() && (was_long || shows_members) {
                lines.push(HoverLine::default());
            }
            was_long = shows_members;
            if shows_members {
                listed += 1;
                lines.extend(self.note(&note.comment, "", usize::MAX));
                lines.extend(self.members(note));
                continue;
            }
            let mut summary = self.code(&note.summary, &note.path, None);
            // 一句话的写法没有语法树，至少给类型名上色。
            let names = note.summary.type_names.iter();
            summary.doc.spans.extend(names.map(|name| DocSpan {
                range: name.range.clone(),
                kind: DocSpanKind::Syntax(HighlightKind::Type),
            }));
            lines.push(summary);
            lines.extend(self.note(&note.comment, INDENT, MAX_NOTE_LINES));
        }
        lines
    }

    /// 类型里有什么。太长的只列开头，点 `… more` 看全部。
    fn members(&self, note: &TypeNote) -> Vec<HoverLine> {
        let code = |line: &CodeLine| self.code(line, &note.path, None);
        if note.members.len() <= MAX_MEMBER_LINES {
            return note.members.iter().map(code).collect();
        }
        // 最后的右括号也写上；Python 没有。
        let end = note
            .members
            .last()
            .filter(|line| line.text.starts_with('}'));
        let shown = &note.members[..MAX_MEMBER_LINES - 1 - usize::from(end.is_some())];
        let mut lines: Vec<_> = shown.iter().map(code).collect();
        let mut more = HoverLine::default();
        more.doc.decorate(INDENT, 0);
        decorate(&mut more.doc, "… more", DocSpanKind::Link);
        let link = link_to(note).map(|link| (INDENT.len()..more.doc.text.len(), link));
        more.links.extend(link);
        lines.push(more);
        lines.extend(end.map(code));
        lines
    }

    /// 注释的第一段，超过 `max_lines` 行就截断。
    fn note(&self, comment: &str, indent: &str, max_lines: usize) -> Vec<HoverLine> {
        let paragraph = comment.lines().take_while(|line| !line.trim().is_empty());
        let paragraph = paragraph.collect::<Vec<_>>().join(" ");
        if paragraph.is_empty() {
            return Vec::new();
        }
        let width = self.max_width.saturating_sub(INDENT.len()).clamp(1, 76);
        let mut parts = wrap_ranges(&paragraph, width);
        let is_cut = parts.len() > max_lines;
        parts.truncate(max_lines);
        let count = parts.len();
        let lines = parts.into_iter().enumerate().map(|(index, part)| {
            let mut text = paragraph[part].trim_end().to_string();
            if is_cut && index + 1 == count {
                text.truncate(truncate_to_width(&text, width - 1));
                text.push('…');
            }
            let mut line = DocLine::default();
            line.decorate(&format!("{indent}{text}"), 0);
            line.into()
        });
        lines.collect()
    }

    fn usages(&self, usages: &Usages) -> Vec<HoverLine> {
        if usages.total == 0 {
            return Vec::new();
        }
        let mut title = DocLine::default();
        let places = if usages.total == 1 { "place" } else { "places" };
        let used = format!("Used in {} {places}", usages.total);
        decorate(&mut title, &used, DocSpanKind::Bold);
        if usages.is_partial {
            decorate(&mut title, " so far, still indexing", DocSpanKind::Marker);
        }
        let mut lines = vec![title.into()];
        // 别的文件的路径可能很长，和当前文件的各自对齐，不挤占这边的地方。
        let is_here = |row: &UsageRow| !row.place.contains(':');
        for rows in usages
            .rows
            .chunk_by(|row, next| is_here(row) == is_here(next))
        {
            lines.extend(self.usage_rows(rows));
        }
        let mut rest = Vec::new();
        if usages.more > 0 {
            rest.push(format!("+{} more", usages.more));
        }
        if usages.in_tests > 0 {
            rest.push(format!("+{} in tests", usages.in_tests));
        }
        if !rest.is_empty() {
            let mut line = DocLine::default();
            line.decorate("  ", 0);
            decorate(&mut line, &rest.join(", "), DocSpanKind::Marker);
            lines.push(line.into());
        }
        lines
    }

    fn usage_rows(&self, rows: &[UsageRow]) -> Vec<HoverLine> {
        let widest = |text: fn(&UsageRow) -> usize| rows.iter().map(text).max().unwrap_or(0);
        let place_width = widest(|row| row.place.width());
        let function_width = widest(|row| row.function.width());
        let count_width = widest(|row| times(row.count).width());
        let lines = rows.iter().map(|row| {
            let mut line = DocLine::default();
            let mut links = Vec::new();
            let pad = |text: &str, width: usize| " ".repeat(width - text.width());
            let count = times(row.count);
            line.decorate("  ", 0);
            // 行号靠右对齐，文件名靠左。
            let place_pad = pad(&row.place, place_width);
            if row.place.contains(':') {
                decorate(&mut line, &row.place, DocSpanKind::Marker);
                line.decorate(&place_pad, 0);
            } else {
                line.decorate(&place_pad, 0);
                decorate(&mut line, &row.place, DocSpanKind::Marker);
            }
            line.decorate("  ", 0);
            if let Some((path, at)) = row.declared.clone() {
                let start = line.text.len();
                let link = HoverLink::Symbol {
                    name: row.function.clone(),
                    path,
                    at,
                };
                links.push((start..start + row.function.len(), link));
            }
            let function = DocSpanKind::Syntax(HighlightKind::Function);
            decorate(&mut line, &row.function, function);
            line.decorate(&pad(&row.function, function_width), 0);
            if count_width > 0 {
                line.decorate("  ", 0);
                decorate(&mut line, &count, DocSpanKind::Marker);
                line.decorate(&pad(&count, count_width), 0);
            }
            line.decorate("  ", 0);
            append_code(&mut line, &row.code);
            self.clipped(HoverLine { doc: line, links })
        });
        lines.collect()
    }

    fn markdown(&self, text: &str) -> Vec<HoverLine> {
        if text.trim().is_empty() {
            return Vec::new();
        }
        let text = lay_out_markdown(text, self.max_width as u16, self.tab_size);
        text.lines.into_iter().map(HoverLine::from).collect()
    }

    /// 一行代码，里面除了 `own` 的类型名都能点。
    fn code(&self, code: &CodeLine, path: &Path, own: Option<&str>) -> HoverLine {
        let links = code.type_names.iter().filter_map(|name| {
            let text = &code.text[name.range.clone()];
            let link = HoverLink::Symbol {
                name: text.to_string(),
                path: path.to_path_buf(),
                at: name.at,
            };
            (Some(text) != own && text != "Self").then(|| (name.range.clone(), link))
        });
        self.clipped(HoverLine {
            doc: DocLine::code(&code.text, &code.highlights),
            links: links.collect(),
        })
    }

    /// 太长的截掉，末尾加省略号。
    fn clipped(&self, mut line: HoverLine) -> HoverLine {
        if self.width(&line.doc) <= self.max_width {
            return line;
        }
        let end = truncate_to_width(&line.doc.text, self.max_width - 1);
        line.doc = line.doc.slice(0..end);
        line.doc.decorate("…", 0);
        line.links.retain(|(range, _)| range.end <= end);
        line
    }

    fn width(&self, line: &DocLine) -> usize {
        column_of(&line.text, usize::MAX, self.tab_size) as usize
    }
}

/// 只用到一次的不用写。
fn times(count: usize) -> String {
    match count {
        0 | 1 => String::new(),
        _ => format!("×{count}"),
    }
}

fn decorate(line: &mut DocLine, text: &str, kind: DocSpanKind) {
    let start = line.text.len();
    line.decorate(text, 0);
    line.mark(start, kind);
}

fn append_code(line: &mut DocLine, code: &CodeLine) {
    let start = line.text.len();
    line.decorate(&code.text, 0);
    let spans = code.highlights.iter().map(|span| DocSpan {
        range: start + span.start..start + span.end,
        kind: DocSpanKind::Syntax(span.kind),
    });
    line.spans.extend(spans);
}

#[cfg(test)]
#[path = "../../tests/unit/views/hover.rs"]
mod tests;
