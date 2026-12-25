//! Markdown 所见即所得：给每一行分类，再把它排成 [`DocLine`]。

mod inline;
mod math;
mod picture;
mod popup;

pub use math::MathBlock;
pub use picture::MarkdownPicture;
pub use popup::{lay_out as lay_out_markdown, MarkdownText, MarkdownTextCache};

use crate::core::text_window::column_of;
use crate::kernel::editor::{CodeSnippet, HighlightKind, HighlightSpan};
use crate::kernel::language::LanguageId;
use crate::models::slice_to_cow;
use crate::views::doc::{DocLine, DocSpanKind};
use crate::views::math::{FormulaView, Formulas};
use ropey::{Rope, RopeSlice};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::ops::Range;
use std::rc::Rc;

/// 超过这么多字节的代码块不高亮：在里面每改一个字都要重新解析。
const MAX_CODE_LEN: usize = 128 * 1024;

/// 一篇 Markdown 每一行是什么。
pub struct MarkdownDocument {
    blocks: Vec<Block>,
    code: Vec<CodeBlock>,
    tables: Vec<Table>,
    pictures: Vec<MarkdownPicture>,
    math: Vec<MathBlock>,
    /// 公式怎么显示；没有时 `$` 只是普通的字。
    formulas: Option<Rc<Formulas>>,
    version: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Blank,
    Paragraph,
    Heading(u8),
    Bullet,
    Numbered,
    Quote,
    Rule,
    /// 第几个代码块开头和结尾的 ``` 行。
    Fence(usize),
    /// 第几个代码块里的一行。
    Code(usize),
    /// 第几个表格里的一行。
    Table(usize),
    /// 第几张图片，自己占一行。
    Picture(usize),
    /// 第几个公式里的一行。
    Math(usize),
}

struct CodeBlock {
    lang: Option<String>,
    /// 代码所在的行，不含 ``` 行。
    rows: Range<usize>,
    /// 显示到这一块时才解析；不认识的语言是 `None`。
    parsed: OnceCell<Option<CodeSnippet>>,
}

struct Table {
    /// 第一行是表头，第二行是分隔线。
    rows: Range<usize>,
    aligns: Vec<Align>,
    /// 每一列最宽的格子占几列，显示到这个表格时才算。
    widths: OnceCell<Vec<usize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

/// 任务列表里的 `[ ]` 或 `[x]`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskMarker {
    pub is_done: bool,
    /// 方括号在行内的字节范围。
    pub range: Range<usize>,
}

impl MarkdownDocument {
    pub fn new(rope: &Rope, version: u64, formulas: Option<Rc<Formulas>>) -> Self {
        let mut doc = Self {
            blocks: Vec::with_capacity(rope.len_lines()),
            code: Vec::new(),
            tables: Vec::new(),
            pictures: Vec::new(),
            math: Vec::new(),
            formulas,
            version,
        };
        while doc.blocks.len() < rope.len_lines() {
            let row = doc.blocks.len();
            let line = line_text(rope, row);
            let math = doc.formulas.as_ref();
            let math = math.and_then(|_| MathBlock::starting_at(rope, row));
            if let Some(math) = math {
                doc.blocks
                    .resize(math.rows.end, Block::Math(doc.math.len()));
                doc.math.push(math);
            } else if let Some(fence) = Fence::parse(&line) {
                doc.push_code_block(rope, row, fence);
            } else if let Some(table) = Table::starting_at(rope, row) {
                let index = doc.tables.len();
                doc.blocks.resize(table.rows.end, Block::Table(index));
                doc.tables.push(table);
            } else if let Some(picture) = MarkdownPicture::parse(row, &line) {
                doc.blocks.push(Block::Picture(doc.pictures.len()));
                doc.pictures.push(picture);
            } else {
                doc.blocks.push(classify(&line));
            }
        }
        doc
    }

    /// 没有结尾的 ``` 时，代码块一直到文件末尾。
    fn push_code_block(&mut self, rope: &Rope, row: usize, fence: Fence<'_>) {
        let mut rest = row + 1..rope.len_lines();
        let close = rest.clone().find(|row| {
            let line = line_text(rope, *row);
            Fence::parse(&line).is_some_and(|end| end.closes(&fence))
        });
        rest.end = close.unwrap_or(rest.end);
        let index = self.code.len();
        self.blocks.push(Block::Fence(index));
        self.blocks.resize(rest.end, Block::Code(index));
        self.blocks.extend(close.map(|_| Block::Fence(index)));
        self.code.push(CodeBlock {
            lang: fence.info.split_whitespace().next().map(str::to_string),
            rows: rest,
            parsed: OnceCell::new(),
        });
    }

    /// 代码没变的块沿用 `old` 里解析好的结果。
    pub fn reuse(&mut self, old: Self, rope: &Rope) {
        let parsed = old.code.into_iter();
        let mut parsed: Vec<CodeSnippet> = parsed
            .filter_map(|block| block.parsed.into_inner()?)
            .collect();
        for block in &self.code {
            if parsed.is_empty() {
                break;
            }
            let (Some(language), text) = (block.language(), block.text(rope)) else {
                continue;
            };
            if let Some(same) = parsed.iter().position(|code| code.is(language, text)) {
                let _ = block.parsed.set(Some(parsed.swap_remove(same)));
            }
        }
    }

    /// 自己占一行的图片，从上到下。
    pub fn pictures(&self) -> &[MarkdownPicture] {
        &self.pictures
    }

    /// 自己占几行的公式，从上到下。
    pub fn math(&self) -> &[MathBlock] {
        &self.math
    }

    /// 和第 `row` 行一起显示成原文的是哪几行：光标进了公式，整个公式都要看得到原文。
    pub fn source_rows(&self, row: usize) -> Range<usize> {
        match self.block(row) {
            Block::Math(index) => self.math[index].rows.clone(),
            _ => row..row + 1,
        }
    }

    /// 第几个公式在 `width` 列宽的地方怎么显示。
    pub fn math_view(&self, math: &MathBlock, width: u16) -> FormulaView {
        let formulas = self.formulas.as_ref();
        formulas.map_or(FormulaView::Source, |formulas| {
            formulas.display(&math.latex, width)
        })
    }

    /// 公式的宽度变了，用到它们的表格要重新量。
    pub fn measure_again(&mut self) {
        for table in &mut self.tables {
            table.widths.take();
        }
    }

    /// 解析的是哪个版本的文本。
    pub fn version(&self) -> u64 {
        self.version
    }

    fn block(&self, row: usize) -> Block {
        self.blocks.get(row).copied().unwrap_or(Block::Paragraph)
    }

    /// 排版后的一行；`width` 是分隔线要画多长。
    pub fn render_line(&self, row: usize, rope: &Rope, width: usize) -> DocLine {
        let block = self.block(row);
        let source = line_text(rope, row);
        let marker = marker(block, &source);
        let body = marker.end..source.len();
        let math = self.formulas.as_deref();
        let mut line = DocLine::default();
        match block {
            Block::Blank => {}
            Block::Paragraph => inline::render(&mut line, &source, body, math),
            Block::Heading(level) => {
                inline::render(&mut line, &source, body, math);
                line.mark(0, DocSpanKind::Heading(level));
            }
            Block::Bullet => {
                line.copy(&source, 0..marker.start);
                line.decorate("• ", marker.start);
                line.mark(marker.start, DocSpanKind::Marker);
                inline::render(&mut line, &source, body, math);
            }
            Block::Numbered => {
                line.copy(&source, 0..marker.end);
                line.mark(marker.start, DocSpanKind::Marker);
                inline::render(&mut line, &source, body, math);
            }
            Block::Quote => {
                line.copy(&source, 0..marker.start);
                line.decorate("│ ", marker.start);
                line.mark(marker.start, DocSpanKind::QuoteBar);
                let start = line.text.len();
                inline::render(&mut line, &source, body, math);
                line.mark(start, DocSpanKind::Quote);
            }
            Block::Rule => {
                line.decorate(&"─".repeat(width.max(1)), 0);
                line.mark(0, DocSpanKind::Rule);
            }
            Block::Fence(index) => self.code[index].render_fence(&mut line, row, width),
            Block::Code(index) => {
                line = DocLine::code(&source, &self.code[index].highlights(row, rope));
            }
            Block::Table(index) => self.tables[index].render(&mut line, row, rope, math),
            Block::Picture(index) => self.pictures[index].render(&mut line, &source),
            Block::Math(index) => {
                let width = u16::try_from(width).unwrap_or(u16::MAX);
                match self.math_view(&self.math[index], width) {
                    // 公式盖在这几行上面，这里只留出空白。
                    FormulaView::Pixels(_) | FormulaView::Text(_) => {}
                    view => {
                        line.copy(&source, 0..source.len());
                        line.mark(0, math_source_kind(&view));
                    }
                }
            }
        }
        line.finish(source.len());
        line
    }

    /// 光标所在的行显示原文，标记用淡色。
    pub fn source_highlights(&self, row: usize, rope: &Rope) -> Vec<HighlightSpan> {
        let block = self.block(row);
        let source = line_text(rope, row);
        let marker = match block {
            Block::Code(index) => return self.code[index].highlights(row, rope),
            Block::Fence(_) | Block::Rule => 0..source.len(),
            Block::Math(_) => return math_marks(&source),
            _ => marker(block, &source),
        };
        let task = self.task_marker(row, rope);
        let span = HighlightSpan {
            start: marker.start,
            end: task.map_or(marker.end, |task| task.range.end),
            kind: HighlightKind::Comment,
        };
        Vec::from_iter((span.start < span.end).then_some(span))
    }

    pub fn task_marker(&self, row: usize, rope: &Rope) -> Option<TaskMarker> {
        let block = self.block(row);
        if block != Block::Bullet {
            return None;
        }
        let source = line_text(rope, row);
        let start = marker(block, &source).end;
        let (mark, rest) = source[start..].split_at_checked(3)?;
        let is_task = matches!(mark, "[ ]" | "[x]" | "[X]")
            && (rest.is_empty() || rest.starts_with(char::is_whitespace));
        is_task.then_some(TaskMarker {
            is_done: mark != "[ ]",
            range: start..start + 3,
        })
    }
}

impl CodeBlock {
    fn language(&self) -> Option<LanguageId> {
        LanguageId::from_code_fence(self.lang.as_deref()?)
    }

    fn text<'a>(&self, rope: &'a Rope) -> RopeSlice<'a> {
        rope.slice(rope.line_to_char(self.rows.start)..rope.line_to_char(self.rows.end))
    }

    fn highlights(&self, row: usize, rope: &Rope) -> Vec<HighlightSpan> {
        let code = self.parsed.get_or_init(|| {
            let text = self.text(rope);
            let language = self.language();
            let language = language.filter(|_| text.len_bytes() <= MAX_CODE_LEN)?;
            Some(CodeSnippet::new(language, text.into()))
        });
        let row = row - self.rows.start;
        let highlights = code
            .as_ref()
            .and_then(|code| code.highlight(row..row + 1).pop());
        highlights.unwrap_or_default()
    }

    /// ``` 行画成横线，开头那条写上语言。
    fn render_fence(&self, line: &mut DocLine, row: usize, width: usize) {
        if row < self.rows.start {
            line.decorate("─ ", 0);
            let start = line.text.len();
            line.decorate("code", 0);
            if let Some(lang) = &self.lang {
                line.decorate(&format!(": {lang}"), 0);
            }
            line.mark(start, DocSpanKind::Code);
            line.decorate(" ", 0);
        }
        let used = column_of(&line.text, usize::MAX, 1) as usize;
        line.decorate(&"─".repeat(width.max(used + 1) - used), 0);
        line.mark(0, DocSpanKind::Marker);
    }
}

impl Table {
    fn starting_at(rope: &Rope, row: usize) -> Option<Self> {
        let cells = |row| table_cells(&line_text(rope, row));
        let columns = cells(row)?.len();
        let total = rope.len_lines();
        let separator = line_text(rope, row + 1);
        let aligns = table_cells(&separator).filter(|_| row + 1 < total)?;
        let aligns = aligns
            .into_iter()
            .map(|cell| Align::parse(&separator[cell]));
        let aligns = aligns.collect::<Option<Vec<Align>>>()?;
        let is_row = |row: &usize| cells(*row).is_some_and(|cells| cells.len() == columns);
        let end = (row + 2..total).find(|row| !is_row(row)).unwrap_or(total);
        (aligns.len() == columns).then(|| Self {
            rows: row..end,
            aligns,
            widths: OnceCell::new(),
        })
    }

    fn widths(&self, rope: &Rope, math: Option<&Formulas>) -> &[usize] {
        self.widths.get_or_init(|| {
            let mut widths = vec![3; self.aligns.len()];
            for row in self.rows.clone().filter(|row| *row != self.rows.start + 1) {
                let source = line_text(rope, row);
                let cells = table_cells(&source).unwrap_or_default();
                for (width, cell) in widths.iter_mut().zip(cells) {
                    *width = (*width).max(inline_width(&source, cell, math));
                }
            }
            widths
        })
    }

    fn render(&self, line: &mut DocLine, row: usize, rope: &Rope, math: Option<&Formulas>) {
        let widths = self.widths(rope, math);
        if row == self.rows.start + 1 {
            let columns: Vec<String> = widths.iter().map(|width| "─".repeat(*width)).collect();
            line.decorate(&columns.join("─┼─"), 0);
            line.mark(0, DocSpanKind::Marker);
            return;
        }
        let source = line_text(rope, row);
        let cells = table_cells(&source).unwrap_or_default();
        for (column, cell) in cells.into_iter().enumerate() {
            if column > 0 {
                let start = line.text.len();
                line.decorate(" │ ", cell.start);
                line.mark(start, DocSpanKind::Marker);
            }
            let width = inline_width(&source, cell.clone(), math);
            let extra = widths[column].saturating_sub(width);
            let before = match self.aligns[column] {
                Align::Left => 0,
                Align::Center => extra / 2,
                Align::Right => extra,
            };
            line.decorate(&" ".repeat(before), cell.start);
            let start = line.text.len();
            inline::render(line, &source, cell.clone(), math);
            // 各格的宽度按一列算，制表符画出来不止一列。
            let text = line.text.split_off(start).replace('\t', " ");
            line.text.push_str(&text);
            if row == self.rows.start {
                line.mark(start, DocSpanKind::Bold);
            }
            line.decorate(&" ".repeat(extra - before), cell.end);
        }
    }
}

impl Align {
    /// `:---`、`---:`、`:---:`，至少三个减号。
    fn parse(cell: &str) -> Option<Self> {
        let dashes = cell.trim_matches(':');
        if dashes.len() < 3 || dashes.contains(|ch| ch != '-') {
            return None;
        }
        Some(match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => Self::Center,
            (false, true) => Self::Right,
            _ => Self::Left,
        })
    }
}

fn inline_width(source: &str, range: Range<usize>, math: Option<&Formulas>) -> usize {
    let mut line = DocLine::default();
    inline::render(&mut line, source, range, math);
    column_of(&line.text, usize::MAX, 1) as usize
}

/// 用 `|` 隔开的各个格子去掉两边空白后的字节范围；没有 `|` 就不是表格。
fn table_cells(line: &str) -> Option<Vec<Range<usize>>> {
    let mut cells = Vec::new();
    let mut start = 0;
    let mut is_escaped = false;
    for (at, byte) in line.bytes().enumerate() {
        if byte == b'|' && !is_escaped {
            cells.push(start..at);
            start = at + 1;
        }
        is_escaped = byte == b'\\' && !is_escaped;
    }
    if cells.is_empty() {
        return None;
    }
    cells.push(start..line.len());
    for cell in &mut cells {
        let text = &line[cell.clone()];
        cell.start = cell.end - text.trim_start().len();
        cell.end = cell.start + text.trim().len();
    }
    // 行首和行尾的 `|` 外面没有格子。
    if cells.last().is_some_and(Range::is_empty) {
        cells.pop();
    }
    if cells.first().is_some_and(Range::is_empty) {
        cells.remove(0);
    }
    (!cells.is_empty()).then_some(cells)
}

/// 至少三个 ` 或 ~，后面可以写语言。
struct Fence<'a> {
    mark: char,
    len: usize,
    info: &'a str,
}

impl<'a> Fence<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let line = line.trim();
        let mark = line.chars().next().filter(|ch| matches!(ch, '`' | '~'))?;
        let info = line.trim_start_matches(mark);
        let len = line.len() - info.len();
        // 同一行里又出现反引号的是行内代码。
        (len >= 3 && !(mark == '`' && info.contains('`'))).then_some(Self { mark, len, info })
    }

    fn closes(&self, open: &Fence<'_>) -> bool {
        self.mark == open.mark && self.len >= open.len && self.info.is_empty()
    }
}

/// 公式显示成原文时是什么颜色：写错的要看得出来。
fn math_source_kind(view: &FormulaView) -> DocSpanKind {
    match view {
        FormulaView::Invalid(_) => DocSpanKind::Invalid,
        _ => DocSpanKind::Code,
    }
}

/// 光标在公式里时，`$$` 用淡色。
fn math_marks(source: &str) -> Vec<HighlightSpan> {
    let marks = source.match_indices("$$");
    let marks = marks.map(|(at, mark)| HighlightSpan {
        start: at,
        end: at + mark.len(),
        kind: HighlightKind::Comment,
    });
    marks.collect()
}

/// 只看这一行自己是什么。
fn classify(line: &str) -> Block {
    let line = line.trim();
    if line.is_empty() {
        return Block::Blank;
    }
    let hashes = line.len() - line.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && matches!(line.as_bytes().get(hashes), None | Some(b' ')) {
        return Block::Heading(hashes as u8);
    }
    if is_rule(line) {
        return Block::Rule;
    }
    if line.starts_with('>') {
        return Block::Quote;
    }
    if line.starts_with(['-', '*', '+']) && matches!(line.as_bytes().get(1), None | Some(b' ')) {
        return Block::Bullet;
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && line[digits..].starts_with(". ") {
        return Block::Numbered;
    }
    Block::Paragraph
}

/// 至少三个相同的 `-`、`*` 或 `_`，中间可以有空格。
fn is_rule(line: &str) -> bool {
    let mark = line.as_bytes()[0];
    let marks = line.bytes().filter(|byte| *byte == mark).count();
    matches!(mark, b'-' | b'*' | b'_')
        && marks >= 3
        && line.bytes().all(|byte| byte == mark || byte == b' ')
}

/// 行首的 `## `、`- `、`1. `、`> ` 在行内的字节范围；没有时是行首的空范围。
fn marker(block: Block, line: &str) -> Range<usize> {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let len = match block {
        Block::Heading(level) => level.into(),
        Block::Bullet | Block::Quote => 1,
        Block::Numbered => rest.find('.').map_or(0, |dot| dot + 1),
        _ => return 0..0,
    };
    let space = usize::from(rest[len..].starts_with(' '));
    indent..indent + len + space
}

/// 一行的内容，不含换行符；超出末尾时是空的。
fn line_text(rope: &Rope, row: usize) -> Cow<'_, str> {
    let Some(line) = rope.get_line(row) else {
        return Cow::Borrowed("");
    };
    match slice_to_cow(line) {
        Cow::Borrowed(line) => Cow::Borrowed(line.trim_end_matches(['\r', '\n'])),
        Cow::Owned(line) => Cow::Owned(line.trim_end_matches(['\r', '\n']).to_string()),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/markdown.rs"]
mod tests;
