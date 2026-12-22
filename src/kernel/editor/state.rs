use crate::kernel::notes::NoteMark;
use crate::kernel::services::ports::{EditorConfig, LspFoldingRange};
use crate::models::text_change::replay;
use crate::models::{
    diff_edited, rows_after, Cursor, EditHistory, Match, Pos, SearchQuery, TextBuffer, TextChange,
};
use ropey::Rope;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;
use unicode_xid::UnicodeXID;

use super::changes::TabChanges;
use super::diagnostics::TabDiagnostics;
use super::preview::Preview;
use super::search::{SearchPrompt, SearchedText};
use super::snippet::SnippetSession;
use super::syntax::{highlight_lines, LiteralScan, ParseJob, ParsedSyntax, SyntaxDocument};
use super::viewport::{ExtraRows, ScreenRow};
use super::vim::{TabVim, VimState};
use super::{HighlightSpan, LanguageId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskState {
    InSync,
    ReloadedFromDisk { at: Instant },
    ConflictExternalModified,
    MissingOnDisk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReloadCause {
    ExternalSync,
    ManualCommand,
}

impl ReloadCause {
    pub fn allows_dirty_overwrite(self) -> bool {
        matches!(self, Self::ManualCommand)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadRequest {
    pub pane: usize,
    pub path: PathBuf,
    pub cause: ReloadCause,
    pub request_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchBarMode {
    Search,
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchBarField {
    Search,
    Replace,
}

#[derive(Debug)]
pub struct SearchBarState {
    pub visible: bool,
    pub mode: SearchBarMode,
    pub focused_field: SearchBarField,
    pub query: SearchQuery,
    pub replace_text: String,
    pub cursor_pos: usize,
    pub matches: Vec<Match>,
    pub current_match_index: Option<usize>,
    pub last_error: Option<String>,
    pub(super) searched: Option<SearchedText>,
    /// 关掉搜索栏之后仍然标出结果。
    pub lingers: bool,
    /// `n` 往哪边找。
    pub(super) forward: bool,
    pub(super) prompt: Option<SearchPrompt>,
}

impl Default for SearchBarState {
    fn default() -> Self {
        Self {
            visible: false,
            mode: SearchBarMode::Search,
            focused_field: SearchBarField::Search,
            query: SearchQuery::default(),
            replace_text: String::new(),
            cursor_pos: 0,
            matches: Vec::new(),
            current_match_index: None,
            last_error: None,
            searched: None,
            lingers: false,
            forward: true,
            prompt: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct EditorViewportState {
    /// 屏幕最上面是源码的第几行。
    pub line_offset: usize,
    /// 从它的哪一行开始：0 是文字，负数是上面的旧内容，正数是下面的图片。
    pub part_offset: isize,
    pub height: usize,
    pub horiz_offset: u32,
    pub width: usize,
    pub follow_cursor: bool,
}

impl Default for EditorViewportState {
    fn default() -> Self {
        Self {
            line_offset: 0,
            part_offset: 0,
            height: 20,
            horiz_offset: 0,
            width: 80,
            follow_cursor: true,
        }
    }
}

impl EditorViewportState {
    pub(super) fn top(&self) -> ScreenRow {
        ScreenRow {
            line: self.line_offset,
            part: self.part_offset,
        }
    }

    pub(super) fn scroll_to(&mut self, top: ScreenRow) {
        self.line_offset = top.line;
        self.part_offset = top.part;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(u64);

impl TabId {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }
}

pub struct EditorTabState {
    pub id: TabId,
    pub title: String,
    pub path: Option<PathBuf>,
    pub buffer: TextBuffer,
    pub viewport: EditorViewportState,
    pub extra_rows: ExtraRows,
    pub(super) changes: Option<TabChanges>,
    pub history: EditHistory,
    pub dirty: bool,
    pub edit_version: u64,
    /// 上一个版本到现在的改动。重新载入之后没有，说不清改了什么。
    pub last_changes: Vec<TextChange>,
    pub(crate) secondary_cursors: Vec<Cursor>,
    pub(super) cursor_goal_col: Option<usize>,
    pub(super) snippet_session: Option<SnippetSession>,
    pub(super) vim: TabVim,
    pub preview: Option<Preview>,
    pub disk_state: DiskState,
    pub last_reload_request_id: u64,
    pub last_applied_reload_request_id: u64,
    inlay_hints: Option<InlayHintsState>,
    folding: Option<FoldingState>,
    pub(super) diagnostics: TabDiagnostics,
    /// 哪些行有批注。
    pub note_marks: Vec<NoteMark>,
    syntax: Option<SyntaxDocument>,
}

impl std::fmt::Debug for EditorTabState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorTabState")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("path", &self.path)
            .field("dirty", &self.dirty)
            .field("cursor", &self.buffer.cursor())
            .field("lines", &self.buffer.len_lines())
            .finish()
    }
}

impl EditorTabState {
    pub fn from_file(id: TabId, path: PathBuf, content: &str, config: &EditorConfig) -> Self {
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".to_string());

        let buffer = TextBuffer::from_text(content);
        let syntax = SyntaxDocument::for_path(&path, buffer.rope());

        Self {
            id,
            title,
            path: Some(path),
            buffer,
            viewport: EditorViewportState {
                height: config.default_viewport_height,
                ..EditorViewportState::default()
            },
            extra_rows: ExtraRows::new(),
            changes: None,
            history: EditHistory::default(),
            dirty: false,
            edit_version: 0,
            last_changes: Vec::new(),
            secondary_cursors: Vec::new(),
            cursor_goal_col: None,
            snippet_session: None,
            vim: TabVim::default(),
            preview: None,
            disk_state: DiskState::InSync,
            last_reload_request_id: 0,
            last_applied_reload_request_id: 0,
            inlay_hints: None,
            folding: None,
            diagnostics: TabDiagnostics::default(),
            note_marks: Vec::new(),
            syntax,
        }
    }

    pub fn set_path(&mut self, path: PathBuf) {
        self.title = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".to_string());
        self.path = Some(path.clone());
        // 移走的那一下，原来的位置会被当作删掉了。
        if self.disk_state == DiskState::MissingOnDisk {
            self.disk_state = DiskState::InSync;
        }
        self.syntax = SyntaxDocument::for_path(&path, self.buffer.rope());
        self.inlay_hints = None;
        self.diagnostics = TabDiagnostics::default();
        self.clear_folding();
        self.snippet_session = None;
    }

    pub(crate) fn is_multi_cursor(&self) -> bool {
        !self.secondary_cursors.is_empty()
    }

    pub fn next_reload_request_id(&mut self) -> u64 {
        self.last_reload_request_id = self.last_reload_request_id.saturating_add(1);
        self.last_reload_request_id
    }

    pub fn issue_reload_request(
        &mut self,
        pane: usize,
        cause: ReloadCause,
    ) -> Option<ReloadRequest> {
        let path = self.path.clone()?;
        let request_id = self.next_reload_request_id();
        Some(ReloadRequest {
            pane,
            path,
            cause,
            request_id,
        })
    }

    pub fn is_latest_reload(&self, request: &ReloadRequest) -> bool {
        request.request_id >= self.last_reload_request_id
    }

    /// 读到的内容能不能换上去。读文件的这会儿又打了字就不能换，但要记着磁盘上的已经不一样了。
    pub fn accept_reload(&mut self, request: &ReloadRequest) -> bool {
        if !self.is_latest_reload(request) {
            return false;
        }
        if request.request_id == self.last_applied_reload_request_id {
            return false;
        }
        self.last_reload_request_id = request.request_id;
        if self.dirty && !request.cause.allows_dirty_overwrite() {
            self.disk_state = DiskState::ConflictExternalModified;
            return false;
        }
        self.last_applied_reload_request_id = request.request_id;
        true
    }

    pub fn language(&self) -> Option<LanguageId> {
        if let Some(lang) = self.path.as_ref().and_then(|p| LanguageId::from_path(p)) {
            return Some(lang);
        }
        self.syntax.as_ref().map(|s| s.language())
    }

    pub fn is_markdown(&self) -> bool {
        self.path.as_ref().and_then(|p| LanguageId::from_path(p)) == Some(LanguageId::Markdown)
    }

    /// Returns `pos` only when it directly lands on an identifier.
    ///
    /// Pointer-driven interactions should use this exact check instead of the cursor-oriented
    /// backtracking behavior in `identifier_pos_at_or_before`.
    pub fn identifier_pos_at(&self, pos: (usize, usize)) -> Option<(usize, usize)> {
        self.is_identifier_at_pos(pos).then_some(pos)
    }

    /// Returns the nearest identifier position at or immediately before `pos`.
    ///
    /// This makes cursor-based actions (hover, etc.) work when the cursor is placed *after* an
    /// identifier, which is a very common editing state.
    pub fn identifier_pos_at_or_before(&self, pos: (usize, usize)) -> Option<(usize, usize)> {
        let (row, col) = pos;

        // Be forgiving: users often park the cursor on punctuation/whitespace right after a token
        // (e.g. `pred,` or `foo()`), but still expect hover/completion to resolve the identifier.
        const MAX_BACKTRACK: usize = 32;
        let max = col.min(MAX_BACKTRACK);

        for back in 0..=max {
            let candidate = (row, col.saturating_sub(back));
            if self.is_identifier_at_pos(candidate) {
                return Some(candidate);
            }
        }

        None
    }

    fn is_identifier_at_pos(&self, pos: (usize, usize)) -> bool {
        let rope = self.buffer.rope();
        let char_offset = self.buffer.pos_to_char(pos).min(rope.len_chars());
        if char_offset >= rope.len_chars() {
            return false;
        }

        let ch = rope.char(char_offset);
        ch == '_' || UnicodeXID::is_xid_continue(ch)
    }

    /// `char_offset` 处的字符是不是字符串或注释的一部分。
    pub fn is_in_string_or_comment_at_char(&self, char_offset: usize) -> bool {
        let byte_offset = self.buffer.rope().char_to_byte(char_offset);
        self.syntax()
            .is_some_and(|syntax| syntax.is_in_string_or_comment(byte_offset))
    }

    /// 要连着问很多个字符时，用它代替上面的函数。
    pub fn literals(&self) -> LiteralScan<'_> {
        LiteralScan::new(self.syntax())
    }

    /// 在 `char_offset` 处打字会不会写进字符串或注释。和上面只差在单行注释的末尾：
    /// 那里没有注释的字符了，打的字却还是注释。
    pub fn writes_string_or_comment_at_char(&self, char_offset: usize) -> bool {
        let rope = self.buffer.rope();
        let byte_offset = rope.char_to_byte(char_offset);
        self.syntax().is_some_and(|syntax| {
            syntax.is_in_string_or_comment(byte_offset)
                || syntax.is_at_end_of_line_comment(rope, byte_offset)
        })
    }

    /// 第 `lines` 行各自的高亮，很长的行只算 `part(行号)` 那一段；没有这种语言的语法时返回 `None`。
    pub fn highlight_lines(
        &self,
        lines: Range<usize>,
        part: impl Fn(usize) -> Range<usize>,
    ) -> Option<Vec<Vec<HighlightSpan>>> {
        let syntax = self.syntax.as_ref()?;
        let rope = self.buffer.rope();
        Some(highlight_lines(
            syntax.language(),
            syntax.trees(),
            rope,
            lines,
            part,
        ))
    }

    /// 语法树每更新一次就变，和 `edit_version` 一起判断高亮、大纲要不要重算。
    pub fn syntax_revision(&self) -> u64 {
        self.syntax.as_ref().map_or(0, SyntaxDocument::revision)
    }

    pub fn diagnostics(&self) -> &TabDiagnostics {
        &self.diagnostics
    }

    pub fn set_diagnostics(&mut self, diagnostics: TabDiagnostics) {
        self.diagnostics = diagnostics;
    }

    pub fn set_inlay_hints_from_slice(
        &mut self,
        version: u64,
        start_line: usize,
        end_line_exclusive: usize,
        lines: &[Vec<String>],
    ) -> bool {
        let same = self.inlay_hints.as_ref().is_some_and(|s| {
            s.version == version
                && s.start_line == start_line
                && s.end_line_exclusive == end_line_exclusive
                && s.lines.as_slice() == lines
        });
        if same {
            return false;
        }

        self.inlay_hints = Some(InlayHintsState {
            version,
            start_line,
            end_line_exclusive,
            lines: lines.to_vec(),
        });
        true
    }

    pub fn inlay_hint_line(&self, line: usize) -> Option<&[String]> {
        let hints = self.inlay_hints.as_ref()?;
        if line < hints.start_line || line >= hints.end_line_exclusive {
            return None;
        }
        hints
            .lines
            .get(line.saturating_sub(hints.start_line))
            .map(|row| row.as_slice())
    }

    pub fn fold_marker_char(&self, line: u32) -> Option<char> {
        self.folding.as_ref().and_then(|s| s.marker_char(line))
    }

    /// 正在看的是哪一行：光标在屏幕上就是它，滚远了就取屏幕上靠上的一行，空行不算。
    pub fn line_in_view(&self) -> usize {
        let cursor = self.buffer.cursor().0;
        let rows = self.screen_rows(&self.viewport);
        let lines = rows.iter().filter(|row| row.is_text());
        let lines: Vec<usize> = lines.map(|row| row.line).collect();
        match (lines.first(), lines.last()) {
            (Some(&first), Some(&last)) if !(first..=last).contains(&cursor) => {
                let has_text = |&&line: &&usize| {
                    let text = self.buffer.rope().line(line);
                    text.chars().any(|ch| !ch.is_whitespace())
                };
                let near_top = &lines[lines.len() / 4..];
                *near_top.iter().find(has_text).unwrap_or(&near_top[0])
            }
            _ => cursor,
        }
    }

    /// 从一行到另一行按几下 `j`；折叠起来的不算。
    pub fn rows_apart(&self, from: usize, to: usize) -> usize {
        let (top, bottom) = (from.min(to), from.max(to));
        let folding = self.folding.as_ref();
        let hidden = folding.map_or(0, |folding| folding.hidden_lines(top + 1..bottom + 1));
        bottom - top - hidden
    }

    pub(crate) fn is_folded_away(&self, line: usize) -> bool {
        self.prev_visible_row_at_or_before(line) != Some(line)
    }

    pub(crate) fn next_visible_row_after(&self, row: usize) -> Option<usize> {
        let total_lines = self.buffer.len_lines().max(1);
        if row + 1 >= total_lines {
            return None;
        }

        let Some(folding) = self.folding.as_ref() else {
            return Some(row + 1);
        };

        let total = total_lines.min(u32::MAX as usize) as u32;
        folding
            .next_visible_line_at_or_after((row + 1).min(u32::MAX as usize) as u32, total)
            .map(|line| line as usize)
    }

    pub(crate) fn prev_visible_row_before(&self, row: usize) -> Option<usize> {
        if row == 0 {
            return None;
        }

        let Some(folding) = self.folding.as_ref() else {
            return Some(row - 1);
        };

        folding
            .prev_visible_line_at_or_before((row - 1).min(u32::MAX as usize) as u32)
            .map(|line| line as usize)
    }

    pub(crate) fn prev_visible_row_at_or_before(&self, row: usize) -> Option<usize> {
        let total_lines = self.buffer.len_lines().max(1);
        if row >= total_lines {
            return None;
        }

        let Some(folding) = self.folding.as_ref() else {
            return Some(row);
        };

        folding
            .prev_visible_line_at_or_before(row.min(u32::MAX as usize) as u32)
            .map(|line| line as usize)
    }

    pub(super) fn fold_toggle_at_cursor(&mut self, tab_size: u8) -> bool {
        self.fold_at_cursor(FoldingState::toggle, tab_size)
    }

    pub(super) fn fold_close_at_cursor(&mut self, tab_size: u8) -> bool {
        self.fold_at_cursor(FoldingState::collapse, tab_size)
    }

    pub(super) fn fold_open_at_cursor(&mut self, tab_size: u8) -> bool {
        self.fold_at_cursor(FoldingState::expand, tab_size)
    }

    /// 折叠或展开光标所在的那一段。光标被折进去时移到这一段的第一行。
    fn fold_at_cursor(
        &mut self,
        change: impl FnOnce(&mut FoldingState, u32) -> bool,
        tab_size: u8,
    ) -> bool {
        let (row, col) = self.buffer.cursor();
        let Some(folding) = self.folding.as_mut() else {
            return false;
        };
        let Some(start) = folding.target_start_line_for(row as u32) else {
            return false;
        };
        if !change(folding, start) {
            return false;
        }
        if folding.hidden_range_containing(row as u32).is_some() {
            let row = start as usize;
            let pos = (row, col.min(self.buffer.line_grapheme_len(row)));
            self.set_cursors(vec![Cursor {
                goal_col: Some(col),
                ..Cursor::at(pos)
            }]);
        }
        self.follow_cursor(tab_size);
        true
    }

    /// 折叠（展开）所有能折的。光标被折进去时移到看得见的那一行。
    pub(super) fn fold_all(&mut self, folds: bool) -> bool {
        let Some(folding) = self.folding.as_mut() else {
            return false;
        };
        let changed = folding.set_all(folds);
        let (row, col) = self.buffer.cursor();
        let shown = self.prev_visible_row_at_or_before(row).unwrap_or(row);
        if shown != row {
            let col = col.min(self.buffer.line_grapheme_len(shown));
            self.set_cursors(vec![Cursor::at((shown, col))]);
        }
        changed
    }

    /// 光标所在的行被折叠起来了，就展开。
    pub(super) fn unfold_cursor(&mut self) {
        let row = self.buffer.cursor().0 as u32;
        if let Some(folding) = self.folding.as_mut() {
            folding.reveal(row);
        }
    }

    pub fn set_folding_ranges_from_slice(
        &mut self,
        version: u64,
        ranges: &[LspFoldingRange],
    ) -> bool {
        let mut collapsed = self
            .folding
            .as_ref()
            .map(|s| s.collapsed.clone())
            .unwrap_or_default();

        let fold_starts = FoldingState::build_fold_starts(ranges);
        collapsed.retain(|start| fold_starts.contains_key(start));
        let hidden_ranges = FoldingState::build_hidden_ranges(&collapsed, &fold_starts);

        let next = FoldingState {
            version,
            ranges: ranges.to_vec(),
            fold_starts,
            collapsed,
            hidden_ranges,
        };

        let same = self.folding.as_ref().is_some_and(|s| s == &next);
        if same {
            return false;
        }

        self.folding = Some(next);
        true
    }

    pub(crate) fn syntax(&self) -> Option<&SyntaxDocument> {
        self.syntax.as_ref()
    }

    pub(super) fn clear_folding(&mut self) {
        self.folding = None;
    }

    /// 正文已经改好了，语法树和诊断标记跟着更新。
    pub(super) fn follow_changes(&mut self, changes: &[TextChange]) {
        if let Some(syntax) = &mut self.syntax {
            syntax.apply_changes(self.buffer.rope(), changes);
        }
        self.diagnostics.apply_changes(changes);
        self.follow_vim(changes);
        if let Some(folding) = &mut self.folding {
            folding.follow_changes(self.buffer.rope(), changes);
        }
    }

    pub(super) fn next_parse_job(&mut self) -> Option<ParseJob> {
        self.syntax.as_mut()?.next_parse_job(self.buffer.rope())
    }

    pub(super) fn accept_parsed(&mut self, parsed: ParsedSyntax) -> bool {
        self.syntax
            .as_mut()
            .is_some_and(|syntax| syntax.accept(parsed))
    }

    /// 换成别的程序写的内容。光标和看着的地方跟着原来的那一行走。
    pub fn reload_from_content(&mut self, content: &str, config: &EditorConfig) {
        if *self.buffer.rope() == *content {
            // 内容没变，撤销历史还用得着。
            self.on_saved(self.history.revision());
            self.disk_state = DiskState::ReloadedFromDisk { at: Instant::now() };
            return;
        }
        let old = std::mem::replace(&mut self.buffer, TextBuffer::from_text(content));
        let hunks = diff_edited(old.rope(), self.buffer.rope());
        let line_count = self.buffer.len_lines();
        let moved_row = |row| rows_after(&(row..row + 1), &hunks, line_count).start;
        let moved = |(row, col): Pos| {
            let row = moved_row(row);
            (row, col.min(self.buffer.line_grapheme_len(row)))
        };
        let caret = moved(old.cursor());
        let others = self.secondary_cursors.iter();
        let others: Vec<Cursor> = others.map(|c| Cursor::at(moved(c.pos))).collect();
        self.vim.move_marks(|at| {
            let pos = old.char_to_pos(at.min(old.len_chars()));
            self.buffer.pos_to_char(moved(pos))
        });
        self.viewport.line_offset = moved_row(self.viewport.line_offset);
        let carets = std::iter::once(Cursor::at(caret)).chain(others);
        self.set_cursors(carets.collect());
        self.preview = None;
        self.history = EditHistory::default();
        self.dirty = false;
        self.edit_version = self.edit_version.saturating_add(1);
        self.last_changes.clear();
        self.snippet_session = None;
        self.disk_state = DiskState::ReloadedFromDisk { at: Instant::now() };
        self.syntax = self
            .path
            .as_ref()
            .and_then(|p| SyntaxDocument::for_path(p, self.buffer.rope()));
        self.inlay_hints = None;
        self.diagnostics = TabDiagnostics::default();
        self.clear_folding();
        self.refresh_changes();
        self.keep_cursor_in_view(config.tab_size);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/state.rs"]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlayHintsState {
    pub version: u64,
    pub start_line: usize,
    pub end_line_exclusive: usize,
    pub lines: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldingState {
    pub version: u64,
    pub ranges: Vec<LspFoldingRange>,
    fold_starts: FxHashMap<u32, u32>,
    pub collapsed: FxHashSet<u32>,
    hidden_ranges: Vec<(u32, u32)>,
}

/// 一处改动删了、加了几行。
struct LineEdit {
    row: u32,
    /// 从 `row` 的行首改起。
    is_line_start: bool,
    removed: u32,
    /// 删到某一行的行首为止，那一行是完整的。
    ends_with_break: bool,
    added: u32,
}

impl LineEdit {
    /// 原来的第 `line` 行现在是第几行；行首被删掉了就没有了。
    fn moved(&self, line: u32) -> Option<u32> {
        let last = self.row + self.removed;
        let is_whole = match line == last {
            true if self.removed == 0 => self.is_line_start && self.added > 0,
            true => self.ends_with_break,
            false => line > last,
        };
        if is_whole {
            return Some(line - self.removed + self.added);
        }
        let is_untouched = line < self.row || line == self.row && !self.is_line_start;
        (is_untouched || self.removed + self.added == 0).then_some(line)
    }
}

impl FoldingState {
    fn build_fold_starts(ranges: &[LspFoldingRange]) -> FxHashMap<u32, u32> {
        let mut out: FxHashMap<u32, u32> = FxHashMap::default();
        out.reserve(ranges.len().min(1024));

        for range in ranges {
            out.entry(range.start_line)
                .and_modify(|end| *end = (*end).max(range.end_line))
                .or_insert(range.end_line);
        }

        out
    }

    /// 正文改了，折叠跟着行走；语言服务器过一会儿才给新的。`after` 是改完的正文。
    fn follow_changes(&mut self, after: &Rope, changes: &[TextChange]) {
        let breaks = |text: &str| text.matches('\n').count() as u32;
        let moves_lines =
            |change: &TextChange| breaks(&change.deleted) + breaks(&change.inserted) > 0;
        if self.ranges.is_empty() || !changes.iter().any(moves_lines) {
            return;
        }
        replay(after, changes, |rope, change| {
            let row = rope.char_to_line(change.start);
            let is_line_start = rope.line_to_char(row) == change.start;
            let edit = LineEdit {
                row: row as u32,
                is_line_start,
                removed: breaks(&change.deleted),
                ends_with_break: change.deleted.ends_with('\n'),
                added: breaks(&change.inserted),
            };
            let collapsed = std::mem::take(&mut self.collapsed);
            self.ranges.retain_mut(|range| {
                let was_collapsed = collapsed.contains(&range.start_line);
                let ends = edit.moved(range.start_line).zip(edit.moved(range.end_line));
                let Some((start, end)) = ends.filter(|(start, end)| start < end) else {
                    return false;
                };
                (range.start_line, range.end_line) = (start, end);
                if was_collapsed {
                    self.collapsed.insert(start);
                }
                true
            });
        });
        self.fold_starts = Self::build_fold_starts(&self.ranges);
        self.refresh_hidden_ranges();
    }

    fn build_hidden_ranges(
        collapsed: &FxHashSet<u32>,
        fold_starts: &FxHashMap<u32, u32>,
    ) -> Vec<(u32, u32)> {
        let mut ranges = Vec::with_capacity(collapsed.len().min(512));

        for start in collapsed {
            let Some(&end) = fold_starts.get(start) else {
                continue;
            };
            let hidden_start = start.saturating_add(1);
            if end < hidden_start {
                continue;
            }
            ranges.push((hidden_start, end));
        }

        ranges.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            let Some((_, last_end)) = merged.last_mut() else {
                merged.push((start, end));
                continue;
            };

            if start <= last_end.saturating_add(1) {
                *last_end = (*last_end).max(end);
            } else {
                merged.push((start, end));
            }
        }

        merged
    }

    fn marker_char(&self, line: u32) -> Option<char> {
        if !self.fold_starts.contains_key(&line) {
            return None;
        }
        if self.collapsed.contains(&line) {
            Some('▸')
        } else {
            Some('▾')
        }
    }

    fn target_start_line_for(&self, cursor_line: u32) -> Option<u32> {
        if self.fold_starts.contains_key(&cursor_line) {
            return Some(cursor_line);
        }

        let mut best: Option<u32> = None;
        for range in &self.ranges {
            if range.start_line < cursor_line
                && range.end_line >= cursor_line
                && best.is_none_or(|b| range.start_line > b)
            {
                best = Some(range.start_line);
            }
        }
        best
    }

    fn toggle(&mut self, start_line: u32) -> bool {
        match self.collapsed.contains(&start_line) {
            true => self.expand(start_line),
            false => self.collapse(start_line),
        }
    }

    fn collapse(&mut self, start_line: u32) -> bool {
        let changed =
            self.fold_starts.contains_key(&start_line) && self.collapsed.insert(start_line);
        self.refresh_hidden_ranges();
        changed
    }

    fn expand(&mut self, start_line: u32) -> bool {
        let changed = self.collapsed.remove(&start_line);
        self.refresh_hidden_ranges();
        changed
    }

    fn set_all(&mut self, collapsed: bool) -> bool {
        let next = match collapsed {
            true => self.fold_starts.keys().copied().collect(),
            false => FxHashSet::default(),
        };
        let changed = self.collapsed != next;
        self.collapsed = next;
        self.refresh_hidden_ranges();
        changed
    }

    /// 展开盖住 `line` 的每一层。
    fn reveal(&mut self, line: u32) {
        if self.hidden_range_containing(line).is_none() {
            return;
        }
        let fold_starts = &self.fold_starts;
        self.collapsed.retain(|start| {
            let end = fold_starts.get(start).copied().unwrap_or(*start);
            !(*start < line && line <= end)
        });
        self.refresh_hidden_ranges();
    }

    fn refresh_hidden_ranges(&mut self) {
        self.hidden_ranges = Self::build_hidden_ranges(&self.collapsed, &self.fold_starts);
    }

    /// `lines` 里有几行折叠起来了。
    fn hidden_lines(&self, lines: Range<usize>) -> usize {
        let first = self
            .hidden_ranges
            .partition_point(|(_, end)| (*end as usize) < lines.start);
        let ranges = self.hidden_ranges[first..].iter();
        let ranges = ranges.map(|(start, end)| (*start as usize, *end as usize + 1));
        ranges
            .take_while(|(start, _)| *start < lines.end)
            .map(|(start, end)| end.min(lines.end) - start.max(lines.start))
            .sum()
    }

    fn hidden_range_containing(&self, line: u32) -> Option<(u32, u32)> {
        if self.hidden_ranges.is_empty() {
            return None;
        }

        let ranges = self.hidden_ranges.as_slice();
        let idx = ranges.partition_point(|(_, end)| *end < line);
        let (start, end) = *ranges.get(idx)?;
        if line < start {
            return None;
        }
        Some((start, end))
    }

    fn next_visible_line_at_or_after(&self, mut line: u32, total_lines: u32) -> Option<u32> {
        while line < total_lines {
            let Some((_start, end)) = self.hidden_range_containing(line) else {
                return Some(line);
            };
            line = end.saturating_add(1);
        }
        None
    }

    fn prev_visible_line_at_or_before(&self, mut line: u32) -> Option<u32> {
        loop {
            let Some((start, _end)) = self.hidden_range_containing(line) else {
                return Some(line);
            };
            if start == 0 {
                return None;
            }
            line = start.saturating_sub(1);
        }
    }
}

#[derive(Debug)]
pub struct EditorPaneState {
    pub tabs: Vec<EditorTabState>,
    pub active: usize,
    pub search_bar: SearchBarState,
}

impl Default for EditorPaneState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorPaneState {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: 0,
            search_bar: SearchBarState::default(),
        }
    }

    pub fn active_tab(&self) -> Option<&EditorTabState> {
        self.tabs.get(self.active)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut EditorTabState> {
        self.tabs.get_mut(self.active)
    }

    pub fn set_active(&mut self, index: usize) -> bool {
        let index = index.min(self.tabs.len().saturating_sub(1));
        if index == self.active {
            return false;
        }
        self.active = index;
        true
    }

    pub fn open_file(
        &mut self,
        tab_id: TabId,
        path: PathBuf,
        content: &str,
        config: &EditorConfig,
    ) -> bool {
        for (i, tab) in self.tabs.iter().enumerate() {
            if tab.path.as_ref() == Some(&path) {
                return self.set_active(i);
            }
        }

        self.tabs
            .push(EditorTabState::from_file(tab_id, path, content, config));
        self.active = self.tabs.len().saturating_sub(1);
        true
    }

    /// 关掉这些标签页。当前标签页也关掉时，换到它右边那个；右边没有就换到最后一个。
    pub fn close_tabs(&mut self, tab_ids: &[TabId]) -> bool {
        let before = self.tabs.len();
        let closing = |tab: &EditorTabState| tab_ids.contains(&tab.id);
        let shift = self
            .tabs
            .iter()
            .take(self.active)
            .filter(|tab| closing(tab))
            .count();
        self.tabs.retain(|tab| !closing(tab));
        self.active = (self.active - shift).min(self.tabs.len().saturating_sub(1));
        self.tabs.len() != before
    }

    pub fn next_tab(&mut self) -> bool {
        let len = self.tabs.len();
        if len <= 1 {
            return false;
        }
        let prev = self.active;
        self.active = (self.active + 1) % len;
        self.active != prev
    }

    pub fn prev_tab(&mut self) -> bool {
        let len = self.tabs.len();
        if len <= 1 {
            return false;
        }
        let prev = self.active;
        self.active = if self.active == 0 {
            len - 1
        } else {
            self.active - 1
        };
        self.active != prev
    }

    pub fn set_viewport_size(&mut self, width: usize, height: usize) -> bool {
        let width = width.max(1);
        let height = height.max(1);

        let mut changed = false;
        for tab in &mut self.tabs {
            if tab.viewport.width != width {
                tab.viewport.width = width;
                changed = true;
            }
            if tab.viewport.height != height {
                tab.viewport.height = height;
                changed = true;
            }
        }
        changed
    }
}

#[derive(Debug)]
pub struct EditorState {
    pub config: EditorConfig,
    pub vim: VimState,
    pub panes: Vec<EditorPaneState>,
    pub open_paths_version: u64,
    next_tab_id: u64,
}

impl EditorState {
    pub fn new(config: EditorConfig) -> Self {
        Self {
            config,
            vim: VimState::default(),
            panes: vec![EditorPaneState::new()],
            open_paths_version: 0,
            next_tab_id: 1,
        }
    }

    pub(super) fn alloc_tab_id(&mut self) -> TabId {
        let id = TabId::new(self.next_tab_id);
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        id
    }

    /// 打开着这个文件的标签页在哪个面板、是第几个。
    pub fn find_tab(&self, path: &Path) -> Option<(usize, usize)> {
        let mut panes = self.panes.iter().enumerate();
        panes.find_map(|(pane, state)| {
            let mut tabs = state.tabs.iter();
            let index = tabs.position(|tab| tab.path.as_deref() == Some(path))?;
            Some((pane, index))
        })
    }

    pub fn pane_mut(&mut self, pane: usize) -> Option<&mut EditorPaneState> {
        self.panes.get_mut(pane)
    }

    pub fn pane(&self, pane: usize) -> Option<&EditorPaneState> {
        self.panes.get(pane)
    }

    /// 打开着这个文件、且内容仍是该版本的标签页。
    pub(in crate::kernel) fn tabs_at_mut<'a>(
        &'a mut self,
        path: &'a std::path::Path,
        version: u64,
    ) -> impl Iterator<Item = &'a mut EditorTabState> {
        self.panes
            .iter_mut()
            .flat_map(|pane| &mut pane.tabs)
            .filter(move |tab| tab.edit_version == version && tab.path.as_deref() == Some(path))
    }
}
