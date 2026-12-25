//! 审阅改动：所有改过的文件接成一长条，只显示改动和附近几行，宽的时候新旧左右对照。

use crate::core::text_window::{bytes_between, wrap_ranges};
use crate::kernel::editor::{CodeSnippet, LanguageId};
use crate::kernel::notes::{NoteId, Notes, Side};
use crate::kernel::services::ports::{Commit, FileChange};
use crate::models::{diff_lines, diff_words, line_at, Hunk};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::doc::{paint_doc_line, DocLine, DocSpanKind};
use crate::views::editor::right_aligned;
use crate::views::notes::paint_note_mark;
use ropey::Rope;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthStr;

/// 每处改动上下各显示几行没改的。
const CONTEXT: usize = 3;
/// 比这还长的文件不高亮。
const MAX_HIGHLIGHTED: usize = 512 * 1024;
/// 至少这么宽才左右对照。
const SIDE_BY_SIDE_WIDTH: u16 = 110;

/// 一个改过的文件。
#[derive(Debug)]
pub struct ReviewFile {
    pub path: PathBuf,
    /// 相对仓库的路径。
    pub label: String,
    /// 改名之前的路径。
    pub old_label: Option<String>,
    pub change: FileChange,
    /// 上次提交里它能不能执行。
    pub was_executable: bool,
    /// 编辑器里还有没保存的修改。
    pub is_unsaved: bool,
    /// 二进制文件或者太大的文件没有。
    pub diff: Option<ReviewDiff>,
}

impl ReviewFile {
    pub fn hunks(&self) -> &[Hunk] {
        self.diff.as_ref().map_or(&[], |diff| &diff.hunks)
    }

    /// 加了几行，去掉几行。
    pub fn counts(&self) -> (usize, usize) {
        let hunks = self.hunks().iter();
        hunks.fold((0, 0), |(added, removed), hunk| {
            (added + hunk.new.len(), removed + hunk.old.len())
        })
    }
}

#[derive(Debug)]
pub struct ReviewDiff {
    pub old: Rope,
    pub new: Rope,
    hunks: Vec<Hunk>,
    old_code: Option<CodeSnippet>,
    new_code: Option<CodeSnippet>,
}

impl ReviewDiff {
    /// `old` 或 `new` 是 `None` 表示那时没有这个文件。
    pub fn new(path: &Path, old: Option<Rope>, new: Option<Rope>) -> Self {
        let whole = |text: &Rope| 0..shown_lines(text);
        let hunks = match (&old, &new) {
            (Some(old), Some(new)) => diff_lines(old, new),
            (Some(old), None) => vec![Hunk {
                old: whole(old),
                new: 0..0,
            }],
            (None, Some(new)) => vec![Hunk {
                old: 0..0,
                new: whole(new),
            }],
            (None, None) => Vec::new(),
        };
        let code = |text: &Rope| {
            let language = LanguageId::from_path(path);
            let language = language.filter(|_| text.len_bytes() <= MAX_HIGHLIGHTED)?;
            Some(CodeSnippet::new(language, text.clone()))
        };
        let (old, new) = (old.unwrap_or_default(), new.unwrap_or_default());
        Self {
            old_code: code(&old),
            new_code: code(&new),
            hunks: hunks.into_iter().filter(|hunk| !hunk.is_empty()).collect(),
            old,
            new,
        }
    }

    /// 露出来的是 `columns` 这几列。
    fn line(&self, side: Side, row: usize, columns: &Range<u32>, tab_size: u8) -> DocLine {
        let (text, code) = match side {
            Side::Before => (&self.old, &self.old_code),
            Side::Now => (&self.new, &self.new_code),
        };
        let text = line_at(text, row);
        let part = bytes_between(&text, columns, tab_size);
        let highlights = code.as_ref().map(|code| code.highlight_row(row, part));
        DocLine::code(&text, &highlights.unwrap_or_default())
    }

    /// 改过的一行里，和另一边对应的那行不同的字节。
    fn changed_words(&self, hunk: &Hunk, side: Side, row: usize) -> Vec<Range<usize>> {
        let index = match side {
            Side::Before => row - hunk.old.start,
            Side::Now => row - hunk.new.start,
        };
        if index >= hunk.old.len().min(hunk.new.len()) {
            return Vec::new();
        }
        let old = line_at(&self.old, hunk.old.start + index);
        let new = line_at(&self.new, hunk.new.start + index);
        let (removed, added) = diff_words(&old, &new);
        match side {
            Side::Before => removed,
            Side::Now => added,
        }
    }
}

/// 除去末尾换行符后面那个空行，一共几行。
fn shown_lines(text: &Rope) -> usize {
    let lines = text.len_lines();
    match text.line(lines - 1).len_chars() {
        0 => lines - 1,
        _ => lines,
    }
}

/// 长条上的一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewRow {
    /// 文件之间空着的一行。
    Blank,
    /// 提交说明的第几行，排在所有文件前面。
    About(usize),
    File(usize),
    /// 新文件从第 `line` 行起有 `len` 行没改过，没有显示出来。
    Gap {
        file: usize,
        line: usize,
        len: usize,
    },
    /// 没法逐行比较的文件。
    Note(usize),
    /// 旧的第 `old` 行和新的第 `new` 行；属于某处改动时带着它的序号。
    Line {
        file: usize,
        hunk: Option<usize>,
        old: Option<usize>,
        new: Option<usize>,
    },
}

impl ReviewRow {
    pub fn file(self) -> Option<usize> {
        match self {
            Self::Blank | Self::About(_) => None,
            Self::File(file) | Self::Note(file) => Some(file),
            Self::Gap { file, .. } | Self::Line { file, .. } => Some(file),
        }
    }

    /// 是哪个文件的哪一处改动。
    pub fn hunk(self) -> Option<(usize, usize)> {
        match self {
            Self::Line { file, hunk, .. } => Some((file, hunk?)),
            _ => None,
        }
    }
}

/// 选中的几行，`first..=last` 是长条上的序号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewSelection {
    pub first: usize,
    pub last: usize,
    /// 左右对照时选的是哪一边；上下排时一行就是一行，不分。
    pub side: Option<Side>,
}

impl ReviewSelection {
    fn covers(&self, row: usize, side: Side) -> bool {
        let is_this_side = self.side.is_none_or(|selected| selected == side);
        is_this_side && (self.first..=self.last).contains(&row)
    }
}

/// 用户收起了哪些文件，展开了哪些没改过的地方（文件和起始行）。
#[derive(Debug, Default)]
pub struct ReviewFolds {
    pub closed: BTreeSet<PathBuf>,
    pub expanded: BTreeSet<(PathBuf, usize)>,
    /// 提交说明展开着。
    pub shows_message: bool,
}

/// 这次提交是谁什么时候写的；展开时后面接着完整的说明，每行不超过 `width` 格。
pub fn about_commit(commit: &Commit, shows_message: bool, width: u16) -> Vec<String> {
    let Commit {
        author, date, age, ..
    } = commit;
    let fold = if shows_message { "▾" } else { "▸" };
    let mut first = format!(" {fold} {author} · {date} ({age})");
    if let Some(base) = commit.base.as_ref().filter(|_| commit.is_merge) {
        let base: String = base.chars().take(commit.short.len()).collect();
        first.push_str(&format!(" · merge, compared with its first parent {base}"));
    }
    let body: Vec<&str> = commit.body.lines().collect();
    if !shows_message {
        match body.len() {
            0 => {}
            1 => first.push_str(" · 1 more line"),
            count => first.push_str(&format!(" · {count} more lines")),
        }
        return vec![first];
    }
    let mut lines = vec![first, String::new()];
    let gap = if body.is_empty() { None } else { Some("") };
    for line in [commit.subject.as_str()].into_iter().chain(gap).chain(body) {
        let line = line.replace('\t', "    ").replace(char::is_control, "");
        let indent = "   ";
        let room = usize::from(width).saturating_sub(indent.len() + 1).max(1);
        let parts = wrap_ranges(&line, room);
        if parts.is_empty() {
            lines.push(String::new());
        }
        let parts = parts.into_iter();
        lines.extend(parts.map(|part| format!("{indent}{}", &line[part])));
    }
    lines
}

/// 长条从上到下的各行。
pub fn review_rows<'a>(
    files: impl IntoIterator<Item = &'a ReviewFile>,
    folds: &ReviewFolds,
    side_by_side: bool,
) -> Vec<ReviewRow> {
    let mut rows = Vec::new();
    for (index, file) in files.into_iter().enumerate() {
        if index > 0 {
            rows.push(ReviewRow::Blank);
        }
        rows.push(ReviewRow::File(index));
        if folds.closed.contains(&file.path) {
            continue;
        }
        match file.diff.as_ref().filter(|diff| !diff.hunks.is_empty()) {
            Some(diff) => push_diff(&mut rows, index, file, diff, folds, side_by_side),
            None => rows.push(ReviewRow::Note(index)),
        }
    }
    rows
}

fn push_diff(
    rows: &mut Vec<ReviewRow>,
    file: usize,
    info: &ReviewFile,
    diff: &ReviewDiff,
    folds: &ReviewFolds,
    side_by_side: bool,
) {
    let push_same = |rows: &mut Vec<ReviewRow>, old: usize, new: Range<usize>, ends: [usize; 2]| {
        let line = |row: usize| ReviewRow::Line {
            file,
            hunk: None,
            old: Some(old + row - new.start),
            new: Some(row),
        };
        let gap = new.start + ends[0]..new.end.saturating_sub(ends[1]);
        // 只藏一行的话，那句说明也要占一行，不如直接显示。
        let is_hidden = gap.len() > 1 && !folds.expanded.contains(&(info.path.clone(), gap.start));
        if !is_hidden {
            rows.extend(new.clone().map(line));
            return;
        }
        rows.extend((new.start..gap.start).map(line));
        rows.push(ReviewRow::Gap {
            file,
            line: gap.start,
            len: gap.len(),
        });
        rows.extend((gap.end..new.end).map(line));
    };

    let (mut old, mut new) = (0, 0);
    for (index, hunk) in diff.hunks.iter().enumerate() {
        let above = if index == 0 { 0 } else { CONTEXT };
        push_same(rows, old, new..hunk.new.start, [above, CONTEXT]);
        let changed = |old: Option<usize>, new: Option<usize>| ReviewRow::Line {
            file,
            hunk: Some(index),
            old,
            new,
        };
        if side_by_side {
            let height = hunk.old.len().max(hunk.new.len());
            let at = |rows: &Range<usize>, i: usize| rows.clone().nth(i);
            rows.extend((0..height).map(|i| changed(at(&hunk.old, i), at(&hunk.new, i))));
        } else {
            rows.extend(hunk.old.clone().map(|old| changed(Some(old), None)));
            rows.extend(hunk.new.clone().map(|new| changed(None, Some(new))));
        }
        (old, new) = (hunk.old.end, hunk.new.end);
    }
    let end = shown_lines(&diff.new).max(new);
    push_same(rows, old, new..end, [CONTEXT, 0]);
}

pub fn is_side_by_side(width: u16) -> bool {
    width >= SIDE_BY_SIDE_WIDTH
}

/// 正在看的那处改动旁边的按钮。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewButton {
    Note,
    Open,
    Revert,
}

/// 历史提交里的改动不能撤回，`is_read_only` 时没有那个按钮。
fn hunk_buttons(change: FileChange, is_read_only: bool) -> &'static [(ReviewButton, &'static str)] {
    const NOTE: (ReviewButton, &str) = (ReviewButton::Note, " Note ");
    const OPEN: (ReviewButton, &str) = (ReviewButton::Open, " Open ");
    const REVERT: (ReviewButton, &str) = (ReviewButton::Revert, " Revert ");
    match change {
        FileChange::Deleted if is_read_only => &[NOTE],
        _ if is_read_only => &[NOTE, OPEN],
        FileChange::Added => &[NOTE, OPEN],
        FileChange::Deleted => &[NOTE, REVERT],
        FileChange::Modified | FileChange::Renamed => &[NOTE, OPEN, REVERT],
    }
}

/// 点在 `row` 这一行的第 `x` 列，点到了哪个按钮。
pub fn review_button_at(
    change: FileChange,
    is_read_only: bool,
    row: Rect,
    x: u16,
) -> Option<ReviewButton> {
    let mut buttons = right_aligned(row, hunk_buttons(change, is_read_only));
    let hit = buttons.find(|(_, _, area)| area.contains(Pos::new(x, row.y)));
    hit.map(|(button, ..)| button)
}

/// 左右对照时一行分成的两边，中间隔着一条竖线。
fn split_sides(row: Rect) -> (Rect, Rect) {
    let left = Rect::new(row.x, row.y, row.w.saturating_sub(1) / 2, 1);
    let width = row.w.saturating_sub(left.w + 1);
    (left, Rect::new(left.right() + 1, row.y, width, 1))
}

/// 左右对照时，第 `x` 列在哪一边。
pub fn review_side_at(row: Rect, x: u16) -> Side {
    match x < split_sides(row).1.x {
        true => Side::Before,
        false => Side::Now,
    }
}

pub struct ReviewPainter<'a> {
    /// 提交说明；看没提交的改动时是空的。
    pub about: &'a [String],
    pub files: Vec<&'a ReviewFile>,
    /// 看的是历史提交，不能撤回。
    pub is_read_only: bool,
    pub side_by_side: bool,
    /// 向右滚过了几列。
    pub skip: u32,
    pub tab_size: u8,
    /// 正在看的是哪个文件的哪处改动。
    pub current: Option<(usize, usize)>,
    pub folds: &'a ReviewFolds,
    pub selection: Option<ReviewSelection>,
    pub notes: &'a Notes,
    pub theme: &'a Theme,
}

/// 正在画的那一行：长条上的序号、行号占几位。
#[derive(Clone, Copy)]
struct LineAt {
    index: usize,
    digits: u16,
}

impl ReviewPainter<'_> {
    /// 从第 `top` 行起往下画；最上面一直写着正在看哪个文件。返回画了哪些批注标记。
    pub fn paint(
        &self,
        painter: &mut Painter,
        area: Rect,
        rows: &[ReviewRow],
        top: usize,
    ) -> Vec<(Pos, NoteId)> {
        let rows = rows.get(top..).unwrap_or_default();
        let mut marks = Vec::new();
        let theme = self.theme;
        let base = Style::default().bg(theme.editor_bg).fg(theme.palette_fg);
        painter.fill_rect(area, base);
        let longest = self.files.iter().filter_map(|file| file.diff.as_ref());
        let longest = longest.map(|diff| diff.old.len_lines().max(diff.new.len_lines()));
        let digits = longest.max().unwrap_or(1).to_string().len() as u16;

        let mut previous = None;
        for ((y, &row), index) in (area.y..area.bottom()).zip(rows).zip(top..) {
            let line = Rect::new(area.x, y, area.w, 1);
            match row {
                ReviewRow::Blank => {}
                ReviewRow::About(index) => {
                    let color = match index {
                        0 => theme.palette_muted_fg,
                        _ => theme.palette_fg,
                    };
                    let text = self.about[index].as_str();
                    painter.text_clipped(Pos::new(line.x, y), text, base.fg(color), line);
                }
                ReviewRow::File(file) => self.paint_file(painter, line, file),
                ReviewRow::Note(file) => {
                    let text = match &self.files[file].diff {
                        Some(_) => "No lines changed",
                        None => "Not shown: binary or too large",
                    };
                    let at = Pos::new(line.x + 3, y);
                    painter.text_clipped(at, text, base.fg(theme.palette_muted_fg), line);
                }
                ReviewRow::Gap { len, .. } => {
                    let style = base.bg(theme.sidebar_bg).fg(theme.palette_muted_fg);
                    painter.fill_rect(line, style);
                    let text = format!("⋯ {len} unchanged lines");
                    painter.text_clipped(Pos::new(line.x + 3, y), text, style, line);
                }
                ReviewRow::Line {
                    file,
                    hunk,
                    old,
                    new,
                } => {
                    let at = LineAt { index, digits };
                    self.paint_line(painter, line, at, (file, hunk), (old, new), &mut marks);
                    let is_current = hunk.is_some() && self.current == row.hunk();
                    if is_current {
                        let mark = Style::default().fg(theme.focus_border);
                        painter.text_clipped(Pos::new(line.x, y), "▌", mark, line);
                    }
                    if is_current && previous != row.hunk() {
                        self.paint_buttons(painter, line, self.files[file].change);
                    }
                }
            }
            // 最上面一行马上被文件名盖住，按钮画在它下面那行。
            previous = row.hunk().filter(|_| y > area.y);
        }
        if let Some(file) = rows.first().and_then(|row| row.file()) {
            self.paint_file(painter, Rect::new(area.x, area.y, area.w, 1), file);
            marks.retain(|(at, _)| at.y != area.y);
        }
        marks
    }

    fn paint_buttons(&self, painter: &mut Painter, row: Rect, change: FileChange) {
        let theme = self.theme;
        let base = Style::default()
            .bg(theme.palette_selected_bg)
            .fg(theme.palette_selected_fg);
        for (_, label, area) in right_aligned(row, hunk_buttons(change, self.is_read_only)) {
            let style = base.add_mod(Mod::BOLD);
            painter.text_clipped(Pos::new(area.x, area.y), label, style, row);
        }
    }

    /// 文件名那一行：改动种类、路径、加减行数。
    fn paint_file(&self, painter: &mut Painter, row: Rect, index: usize) {
        let theme = self.theme;
        let file = self.files[index];
        let base = Style::default().bg(theme.tab_bar_bg).fg(theme.palette_fg);
        let muted = base.fg(theme.palette_muted_fg);
        painter.fill_rect(row, base);

        let counts = count_labels(theme, file.counts());
        let counts_width: u16 = counts.iter().map(|(text, _)| text.width() as u16 + 1).sum();
        let room = Rect::new(row.x, row.y, row.w.saturating_sub(counts_width + 1), 1);
        let fold = match self.folds.closed.contains(&file.path) {
            true => " ▸ ",
            false => " ▾ ",
        };
        let (letter, color) = change_letter(theme, file.change);
        let name_at = file.label.rfind('/').map_or(0, |slash| slash + 1);
        let (folder, name) = file.label.split_at(name_at);
        let old = file.old_label.as_ref();
        let old = old.map_or(String::new(), |old| format!("  was {old}"));
        let unsaved = if file.is_unsaved { "  ● unsaved" } else { "" };
        let parts = [
            (fold, muted),
            (letter, base.fg(color).add_mod(Mod::BOLD)),
            ("  ", base),
            (folder, muted),
            (name, base.add_mod(Mod::BOLD)),
            (&old, muted),
            (unsaved, base.fg(theme.warning_fg)),
        ];
        paint_parts(painter, room, &parts);
        let counts_area = Rect::new(room.right(), row.y, row.right() - room.right(), 1);
        paint_counts(painter, counts_area, &counts, base);
    }

    fn paint_line(
        &self,
        painter: &mut Painter,
        row: Rect,
        at: LineAt,
        (file, hunk): (usize, Option<usize>),
        (old, new): (Option<usize>, Option<usize>),
        marks: &mut Vec<(Pos, NoteId)>,
    ) {
        let file = self.files[file];
        let Some(diff) = &file.diff else {
            return;
        };
        let hunk = hunk.map(|index| &diff.hunks[index]);
        if !self.side_by_side {
            let (side, line) = match (old, new) {
                (Some(old), None) => (Side::Before, Some(old)),
                (_, new) => (Side::Now, new),
            };
            self.paint_side(painter, row, at, diff, hunk, (side, line));
            // 没改过的一行两边都有，写在改动前那边的批注也在这里看得到。
            let mark = self.paint_note_mark(painter, row, at, file, (side, line));
            let other = || self.paint_note_mark(painter, row, at, file, (Side::Before, old));
            marks.extend(mark.or_else(other));
            return;
        }
        let (left, right) = split_sides(row);
        for (area, side, line) in [(left, Side::Before, old), (right, Side::Now, new)] {
            self.paint_side(painter, area, at, diff, hunk, (side, line));
            marks.extend(self.paint_note_mark(painter, area, at, file, (side, line)));
        }
        let line = Style::default().fg(self.theme.separator);
        painter.text_clipped(Pos::new(left.right(), row.y), "│", line, row);
    }

    /// 一边的一行：行号、加减号和代码；这边没有对应的行时画上斜线。
    fn paint_side(
        &self,
        painter: &mut Painter,
        area: Rect,
        LineAt { index, digits }: LineAt,
        diff: &ReviewDiff,
        hunk: Option<&Hunk>,
        (side, line): (Side, Option<usize>),
    ) {
        let theme = self.theme;
        let base = Style::default().bg(theme.editor_bg).fg(theme.palette_fg);
        let Some(line) = line else {
            let hatch = "╱".repeat(area.w.saturating_sub(1) as usize);
            let style = base.fg(theme.indent_guide_fg);
            painter.text_clipped(Pos::new(area.x + 1, area.y), hatch, style, area);
            return;
        };
        let (sign, fg, bg, kind) = match (hunk, side) {
            (None, _) => (" ", theme.palette_muted_fg, theme.editor_bg, None),
            (_, Side::Before) => {
                let kind = Some(DocSpanKind::Removed);
                ("-", theme.deleted_fg, theme.deleted_bg, kind)
            }
            (_, Side::Now) => {
                let kind = Some(DocSpanKind::Added);
                ("+", theme.added_fg, theme.added_bg, kind)
            }
        };
        let is_selected = self.selection.is_some_and(|at| at.covers(index, side));
        let base = match is_selected {
            true => base.bg(theme.palette_selected_bg),
            false => base.bg(bg),
        };
        painter.fill_rect(area, base);
        let number = (line + 1).to_string();
        let number_x = area.x + 1 + digits.saturating_sub(number.len() as u16);
        painter.text_clipped(Pos::new(number_x, area.y), number, base.fg(fg), area);
        let sign_x = area.x + digits + 2;
        painter.text_clipped(Pos::new(sign_x, area.y), sign, base.fg(fg), area);

        let columns = self.skip..self.skip + u32::from(area.w);
        let mut text = diff.line(side, line, &columns, self.tab_size);
        if let (Some(hunk), Some(kind)) = (hunk, kind) {
            for words in diff.changed_words(hunk, side, line) {
                text.mark_source(words, kind);
            }
        }
        let text_x = (sign_x + 2).min(area.right());
        let room = Rect::new(text_x, area.y, area.right() - text_x, 1);
        paint_doc_line(painter, room, &text, self.skip, self.tab_size, theme, base);
        if is_selected {
            // 改动处的底色让给选区，不然分不清选到了哪里。
            let selected = Style::default().bg(theme.palette_selected_bg);
            painter.style_rect(area, selected);
        }
    }

    /// 行号后面空着的那一格写批注标记，返回写在哪、是哪条。
    fn paint_note_mark(
        &self,
        painter: &mut Painter,
        area: Rect,
        LineAt { digits, .. }: LineAt,
        file: &ReviewFile,
        (side, line): (Side, Option<usize>),
    ) -> Option<(Pos, NoteId)> {
        let mark = self.notes.mark_at(&file.path, side, line?)?;
        let at = Pos::new(area.x + digits + 1, area.y);
        paint_note_mark(painter, at, &mark, line?, self.theme);
        area.contains(at).then_some((at, mark.id))
    }

    /// 右边的文件列表，从第 `first` 个文件起。
    pub fn paint_list(
        &self,
        painter: &mut Painter,
        area: Rect,
        first: usize,
        current: Option<usize>,
    ) {
        let theme = self.theme;
        let base = Style::default().bg(theme.sidebar_bg).fg(theme.palette_fg);
        painter.fill_rect(area, base);
        let files = self.files.iter().enumerate().skip(first);
        for (y, (index, file)) in (area.y..area.bottom()).zip(files) {
            let row = Rect::new(area.x, y, area.w, 1);
            let is_current = current == Some(index);
            let base = match is_current {
                true => base
                    .bg(theme.palette_selected_bg)
                    .fg(theme.palette_selected_fg),
                false => base,
            };
            painter.fill_rect(row, base);
            let muted = match is_current {
                true => base,
                false => base.fg(theme.palette_muted_fg),
            };
            let counts = count_labels(theme, file.counts());
            let counts_width: u16 = counts.iter().map(|(text, _)| text.width() as u16 + 1).sum();
            let counts_x = row.right().saturating_sub(counts_width + 1).max(row.x);
            let room = Rect::new(row.x, y, (counts_x - row.x).saturating_sub(1), 1);
            let (letter, color) = change_letter(theme, file.change);
            let name_at = file.label.rfind('/').map_or(0, |slash| slash + 1);
            let (folder, name) = file.label.split_at(name_at);
            let parts = [
                (" ", base),
                (letter, base.fg(color)),
                (" ", base),
                (name, base),
                (
                    if file.is_unsaved { " ●" } else { "" },
                    base.fg(theme.warning_fg),
                ),
                ("  ", base),
                (folder.trim_end_matches('/'), muted),
            ];
            paint_parts(painter, room, &parts);
            let counts_area = Rect::new(counts_x, y, row.right() - counts_x, 1);
            paint_counts(painter, counts_area, &counts, base);
        }
    }
}

fn change_letter(theme: &Theme, change: FileChange) -> (&'static str, Color) {
    match change {
        FileChange::Added => ("A", theme.added_fg),
        FileChange::Modified => ("M", theme.modified_fg),
        FileChange::Deleted => ("D", theme.deleted_fg),
        FileChange::Renamed => ("R", theme.modified_fg),
    }
}

/// `+3 −1` 两段，是零的不写。
pub fn count_labels(theme: &Theme, (added, removed): (usize, usize)) -> Vec<(String, Color)> {
    let labels = [
        (added, "+", theme.added_fg),
        (removed, "−", theme.deleted_fg),
    ];
    let labels = labels.into_iter().filter(|(count, ..)| *count > 0);
    labels
        .map(|(count, sign, color)| (format!("{sign}{count}"), color))
        .collect()
}

/// 一段接一段写加减行数，段与段之间空一格。返回写到了哪一列。
pub fn paint_counts(
    painter: &mut Painter,
    area: Rect,
    counts: &[(String, Color)],
    base: Style,
) -> u16 {
    let mut x = area.x;
    for (text, color) in counts {
        painter.text_clipped(Pos::new(x, area.y), text.as_str(), base.fg(*color), area);
        x += text.width() as u16 + 1;
    }
    x
}

fn paint_parts(painter: &mut Painter, area: Rect, parts: &[(&str, Style)]) {
    let mut x = area.x;
    for (text, style) in parts {
        painter.text_clipped(Pos::new(x, area.y), *text, *style, area);
        x = x.saturating_add(text.width() as u16);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/views/review.rs"]
mod tests;
