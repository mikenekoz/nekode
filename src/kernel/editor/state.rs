use crate::kernel::services::ports::{EditorConfig, LspFoldingRange, Match};
use crate::models::{
    EditHistory, EditOp, Granularity, OpId, OpKind, SecondaryCursor, Selection, TextBuffer,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime};
use unicode_xid::UnicodeXID;

use super::diagnostics::TabDiagnostics;
use super::syntax::SyntaxDocument;
use super::syntax_highlight_cache::AsyncSyntaxHighlightCache;
use super::{viewport, HighlightSpan, LanguageId};

type SharedSyntaxHighlightLines = Arc<Vec<Arc<Vec<HighlightSpan>>>>;

#[derive(Debug, Clone)]
pub enum DiskState {
    InSync,
    ReloadedFromDisk { at: Instant },
    ConflictExternalModified,
    MissingOnDisk,
}

#[derive(Debug, Clone)]
pub struct DiskSnapshot {
    pub modified: Option<SystemTime>,
    pub size: Option<u64>,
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
    pub search_text: String,
    pub replace_text: String,
    pub cursor_pos: usize,
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub matches: Vec<Match>,
    pub current_match_index: Option<usize>,
    pub searching: bool,
    pub active_search_id: Option<u64>,
    pub last_error: Option<String>,
}

impl Default for SearchBarState {
    fn default() -> Self {
        Self {
            visible: false,
            mode: SearchBarMode::Search,
            focused_field: SearchBarField::Search,
            search_text: String::new(),
            replace_text: String::new(),
            cursor_pos: 0,
            case_sensitive: false,
            use_regex: false,
            matches: Vec::new(),
            current_match_index: None,
            searching: false,
            active_search_id: None,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct EditorViewportState {
    pub line_offset: usize,
    pub height: usize,
    pub horiz_offset: u32,
    pub width: usize,
    pub follow_cursor: bool,
}

impl Default for EditorViewportState {
    fn default() -> Self {
        Self {
            line_offset: 0,
            height: 20,
            horiz_offset: 0,
            width: 80,
            follow_cursor: true,
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SnippetTabstop {
    pub(crate) index: u32,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SnippetSession {
    tabstops: Vec<SnippetTabstop>,
    active: usize,
}

impl SnippetSession {
    fn new(insertion_start_char: usize, tabstops: Vec<SnippetTabstop>) -> Option<Self> {
        if tabstops.is_empty() {
            return None;
        }

        let mut deduped: std::collections::BTreeMap<u32, SnippetTabstop> =
            std::collections::BTreeMap::new();

        for tabstop in tabstops {
            let has = deduped.contains_key(&tabstop.index);
            if has {
                continue;
            }

            let start = insertion_start_char.saturating_add(tabstop.start);
            let end = insertion_start_char.saturating_add(tabstop.end);
            let (start, end) = if start <= end {
                (start, end)
            } else {
                (end, start)
            };
            deduped.insert(
                tabstop.index,
                SnippetTabstop {
                    index: tabstop.index,
                    start,
                    end,
                },
            );
        }

        if !deduped.keys().any(|idx| *idx > 0) {
            return None;
        }

        let mut ordered = deduped.into_values().collect::<Vec<_>>();
        ordered.sort_by_key(|t| if t.index == 0 { u32::MAX } else { t.index });

        Some(Self {
            tabstops: ordered,
            active: 0,
        })
    }
}

pub struct EditorTabState {
    pub id: TabId,
    pub title: String,
    pub path: Option<PathBuf>,
    pub buffer: TextBuffer,
    pub viewport: EditorViewportState,
    pub history: EditHistory,
    pub dirty: bool,
    pub edit_version: u64,
    pub last_edit_op_id: Option<OpId>,
    pub(crate) secondary_cursors: Vec<SecondaryCursor>,
    pub(super) cursor_goal_col: Option<usize>,
    snippet_session: Option<SnippetSession>,
    pub disk_state: DiskState,
    pub saved_snapshot: Option<DiskSnapshot>,
    pub last_reload_request_id: u64,
    pub last_applied_reload_request_id: u64,
    inlay_hints: Option<InlayHintsState>,
    folding: Option<FoldingState>,
    pub(super) diagnostics: TabDiagnostics,
    syntax: Option<SyntaxDocument>,
    pub(super) syntax_highlight_cache: Option<AsyncSyntaxHighlightCache>,
    pub(super) syntax_highlight_last_requested_version: u64,
    pub(super) syntax_highlight_inflight_version: Option<u64>,
    pub(super) syntax_highlight_pending_version: Option<u64>,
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
    pub fn untitled(id: TabId, config: &EditorConfig) -> Self {
        let buffer = TextBuffer::new();
        let history = EditHistory::new();
        Self {
            id,
            title: "Untitled".to_string(),
            path: None,
            buffer,
            viewport: EditorViewportState {
                height: config.default_viewport_height,
                ..EditorViewportState::default()
            },
            history,
            dirty: false,
            edit_version: 0,
            last_edit_op_id: None,
            secondary_cursors: Vec::new(),
            cursor_goal_col: None,
            snippet_session: None,
            disk_state: DiskState::InSync,
            saved_snapshot: None,
            last_reload_request_id: 0,
            last_applied_reload_request_id: 0,
            inlay_hints: None,
            folding: None,
            diagnostics: TabDiagnostics::default(),
            syntax: None,
            syntax_highlight_cache: None,
            syntax_highlight_last_requested_version: u64::MAX,
            syntax_highlight_inflight_version: None,
            syntax_highlight_pending_version: None,
        }
    }

    pub fn from_file(id: TabId, path: PathBuf, content: &str, config: &EditorConfig) -> Self {
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".to_string());

        let buffer = TextBuffer::from_text(content);
        let history = EditHistory::new();
        let syntax = SyntaxDocument::for_path(&path, buffer.rope());
        let syntax_highlight_cache = syntax
            .as_ref()
            .map(|_| AsyncSyntaxHighlightCache::new_for_rope(buffer.rope()));

        Self {
            id,
            title,
            path: Some(path),
            buffer,
            viewport: EditorViewportState {
                height: config.default_viewport_height,
                ..EditorViewportState::default()
            },
            history,
            dirty: false,
            edit_version: 0,
            last_edit_op_id: None,
            secondary_cursors: Vec::new(),
            cursor_goal_col: None,
            snippet_session: None,
            disk_state: DiskState::InSync,
            saved_snapshot: None,
            last_reload_request_id: 0,
            last_applied_reload_request_id: 0,
            inlay_hints: None,
            folding: None,
            diagnostics: TabDiagnostics::default(),
            syntax,
            syntax_highlight_cache,
            syntax_highlight_last_requested_version: u64::MAX,
            syntax_highlight_inflight_version: None,
            syntax_highlight_pending_version: None,
        }
    }

    pub fn set_path(&mut self, path: PathBuf) {
        self.title = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".to_string());
        self.path = Some(path.clone());
        self.syntax = SyntaxDocument::for_path(&path, self.buffer.rope());
        self.syntax_highlight_cache = self
            .syntax
            .as_ref()
            .map(|_| AsyncSyntaxHighlightCache::new_for_rope(self.buffer.rope()));
        self.syntax_highlight_last_requested_version = u64::MAX;
        self.syntax_highlight_inflight_version = None;
        self.syntax_highlight_pending_version = None;
        self.inlay_hints = None;
        self.diagnostics = TabDiagnostics::default();
        self.clear_folding();
        self.snippet_session = None;
    }

    pub(crate) fn begin_snippet_session(
        &mut self,
        insertion_start_char: usize,
        tabstops: Vec<SnippetTabstop>,
    ) {
        self.snippet_session = SnippetSession::new(insertion_start_char, tabstops);
    }

    pub(crate) fn cancel_snippet_session(&mut self) {
        self.snippet_session = None;
    }

    pub(crate) fn snippet_active_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let session = self.snippet_session.as_ref()?;
        let tabstop = *session.tabstops.get(session.active)?;

        let len_chars = self.buffer.len_chars();
        let start_char = tabstop.start.min(len_chars);
        let end_char = tabstop.end.min(len_chars).max(start_char);

        let start = self.buffer.cursor_pos_from_char_offset(start_char);
        let end = self.buffer.cursor_pos_from_char_offset(end_char);
        Some((start, end))
    }

    pub(crate) fn snippet_move_next(&mut self, tab_size: u8) -> bool {
        let Some(session) = self.snippet_session.as_mut() else {
            return false;
        };

        if session.active.saturating_add(1) >= session.tabstops.len() {
            self.snippet_session = None;
            return false;
        }

        session.active = session.active.saturating_add(1);
        let target = session.tabstops[session.active];
        self.apply_snippet_tabstop(target, tab_size);
        true
    }

    pub(crate) fn snippet_move_prev(&mut self, tab_size: u8) -> bool {
        let Some(session) = self.snippet_session.as_mut() else {
            return false;
        };

        if session.active == 0 {
            return false;
        }

        session.active = session.active.saturating_sub(1);
        let target = session.tabstops[session.active];
        self.apply_snippet_tabstop(target, tab_size);
        true
    }

    pub(crate) fn snippet_apply_edit(&mut self, op: &EditOp) {
        let Some(session) = self.snippet_session.as_mut() else {
            return;
        };
        let Some(active) = session.tabstops.get_mut(session.active) else {
            self.snippet_session = None;
            return;
        };

        let (edit_start, deleted_len, inserted_len) = match &op.kind {
            OpKind::Insert { char_offset, text } => (*char_offset, 0usize, text.chars().count()),
            OpKind::Delete { start, end, .. } => (*start, end.saturating_sub(*start), 0usize),
            OpKind::Replace {
                start,
                end,
                inserted,
                ..
            } => (*start, end.saturating_sub(*start), inserted.chars().count()),
            OpKind::Batch { .. } => {
                self.snippet_session = None;
                return;
            }
        };

        let edit_end = edit_start.saturating_add(deleted_len);
        if edit_start < active.start || edit_end > active.end {
            self.snippet_session = None;
            return;
        }

        // `$0` is the final cursor landing point, not an editable placeholder that should
        // keep snippet mode alive while the user types real content.
        if active.index == 0 {
            self.snippet_session = None;
            return;
        }

        let delta = inserted_len as isize - deleted_len as isize;
        if delta == 0 {
            return;
        }

        active.end = (active.end as isize + delta)
            .max(active.start as isize)
            .max(0) as usize;

        for (idx, tabstop) in session.tabstops.iter_mut().enumerate() {
            if idx == session.active {
                continue;
            }

            if tabstop.end <= edit_start {
                continue;
            }

            if tabstop.start >= edit_end {
                tabstop.start = (tabstop.start as isize + delta).max(0) as usize;
                tabstop.end = (tabstop.end as isize + delta).max(tabstop.start as isize) as usize;
                continue;
            }

            self.snippet_session = None;
            return;
        }

        let len_chars = self.buffer.len_chars();
        for tabstop in &mut session.tabstops {
            tabstop.start = tabstop.start.min(len_chars);
            tabstop.end = tabstop.end.min(len_chars).max(tabstop.start);
        }
    }

    fn apply_snippet_tabstop(&mut self, tabstop: SnippetTabstop, tab_size: u8) {
        self.viewport.follow_cursor = true;

        let len_chars = self.buffer.len_chars();
        let start_char = tabstop.start.min(len_chars);
        let end_char = tabstop.end.min(len_chars).max(start_char);

        if start_char < end_char {
            let start = self.buffer.cursor_pos_from_char_offset(start_char);
            let end = self.buffer.cursor_pos_from_char_offset(end_char);

            self.buffer
                .set_selection(Some(Selection::new(start, Granularity::Char)));
            self.buffer.update_selection_cursor(end);
            self.buffer.set_cursor(end.0, end.1);
        } else {
            let cursor = self.buffer.cursor_pos_from_char_offset(start_char);
            self.buffer.clear_selection();
            self.buffer.set_cursor(cursor.0, cursor.1);
        }

        self.reset_cursor_goal_col();
        viewport::clamp_and_follow(&mut self.viewport, &self.buffer, tab_size);
    }

    pub(crate) fn reset_cursor_goal_col(&mut self) {
        self.cursor_goal_col = None;
    }

    pub(crate) fn cursor_goal_col_or_current(&self) -> usize {
        self.cursor_goal_col.unwrap_or(self.buffer.cursor().1)
    }

    pub(crate) fn set_cursor_goal_col(&mut self, col: usize) {
        self.cursor_goal_col = Some(col);
    }

    pub(crate) fn is_multi_cursor(&self) -> bool {
        !self.secondary_cursors.is_empty()
    }

    pub(crate) fn clear_secondary_cursors(&mut self) {
        self.secondary_cursors.clear();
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

    pub fn can_apply_reload(&mut self, request: &ReloadRequest) -> bool {
        if request.request_id < self.last_reload_request_id {
            return false;
        }
        if request.request_id == self.last_applied_reload_request_id {
            return false;
        }
        self.last_reload_request_id = request.request_id;
        if self.dirty && !request.cause.allows_dirty_overwrite() {
            return false;
        }
        self.last_applied_reload_request_id = request.request_id;
        true
    }

    pub fn display_title(&self) -> String {
        let prefix = match &self.disk_state {
            DiskState::ConflictExternalModified => "\u{26a0} ",
            DiskState::MissingOnDisk => "\u{2717} ",
            _ if self.dirty => "\u{25cf} ",
            _ => "",
        };
        format!("{}{}", prefix, self.title)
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

    pub fn is_in_string_or_comment_at_char(&self, char_offset: usize) -> bool {
        let Some(syntax) = self.syntax.as_ref() else {
            return false;
        };
        let rope = self.buffer.rope();
        let char_offset = char_offset.min(rope.len_chars());
        let byte_offset = rope.char_to_byte(char_offset);
        syntax.is_in_string_or_comment(byte_offset)
    }

    pub fn is_in_string_or_comment_at_cursor(&self) -> bool {
        let (row, col) = self.buffer.cursor();
        let char_offset = self.buffer.pos_to_char((row, col));
        self.is_in_string_or_comment_at_char(char_offset)
    }

    pub fn highlight_lines_shared(
        &self,
        start_line: usize,
        end_line_exclusive: usize,
    ) -> Option<SharedSyntaxHighlightLines> {
        let syntax = self.syntax.as_ref()?;
        let cache = self.syntax_highlight_cache.as_ref()?;

        if start_line >= end_line_exclusive {
            return Some(Arc::new(Vec::new()));
        }

        let total_lines = self.buffer.len_lines().max(1);
        let start_line = start_line.min(total_lines);
        let end_line_exclusive = end_line_exclusive.min(total_lines);
        if start_line >= end_line_exclusive {
            return Some(Arc::new(Vec::new()));
        }

        let any_dirty = (start_line..end_line_exclusive).any(|line| cache.is_line_dirty(line));
        let full_fallback_lines = any_dirty.then(|| {
            super::syntax::highlight_lines_for_range(
                syntax.language(),
                syntax.tree(),
                self.buffer.rope(),
                start_line,
                end_line_exclusive,
            )
        });

        let empty: Arc<Vec<HighlightSpan>> = Arc::new(Vec::new());
        let mut out: Vec<Arc<Vec<HighlightSpan>>> =
            Vec::with_capacity(end_line_exclusive - start_line);
        for (idx, line) in (start_line..end_line_exclusive).enumerate() {
            let cached = cache
                .line(line)
                .map(Arc::clone)
                .unwrap_or_else(|| Arc::clone(&empty));
            if !cache.is_line_dirty(line) {
                out.push(cached);
                continue;
            }

            let fallback = full_fallback_lines
                .as_ref()
                .and_then(|lines| lines.get(idx))
                .cloned()
                .unwrap_or_default();
            out.push(Arc::new(fallback));
        }
        Some(Arc::new(out))
    }

    pub fn inlay_hint_lines(
        &self,
        start_line: usize,
        end_line_exclusive: usize,
    ) -> Option<&[Vec<String>]> {
        let hints = self.inlay_hints.as_ref()?;
        if start_line < hints.start_line || end_line_exclusive > hints.end_line_exclusive {
            return None;
        }
        let start = start_line.saturating_sub(hints.start_line);
        let end = end_line_exclusive
            .saturating_sub(hints.start_line)
            .min(hints.lines.len());
        if start >= end {
            return None;
        }
        Some(&hints.lines[start..end])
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

    pub(crate) fn inlay_hint_line(&self, line: usize) -> Option<&[String]> {
        let hints = self.inlay_hints.as_ref()?;
        if line < hints.start_line || line >= hints.end_line_exclusive {
            return None;
        }
        hints
            .lines
            .get(line.saturating_sub(hints.start_line))
            .map(|row| row.as_slice())
    }

    pub(crate) fn fold_marker_char(&self, line: u32) -> Option<char> {
        self.folding.as_ref().and_then(|s| s.marker_char(line))
    }

    pub(crate) fn folding_version(&self) -> Option<u64> {
        self.folding.as_ref().map(|s| s.version)
    }

    pub(crate) fn has_folding_ranges(&self) -> bool {
        self.folding.as_ref().is_some_and(|s| !s.ranges.is_empty())
    }

    pub(crate) fn visible_lines_in_viewport(&self, start_line: usize, height: usize) -> Vec<usize> {
        let total_lines = self.buffer.len_lines().max(1);
        if height == 0 {
            return Vec::new();
        }

        let start_line = start_line.min(total_lines.saturating_sub(1));

        let Some(folding) = self
            .folding
            .as_ref()
            .filter(|s| !s.hidden_ranges.is_empty())
        else {
            let end = (start_line + height).min(total_lines);
            return (start_line..end).collect();
        };

        let total = total_lines.min(u32::MAX as usize) as u32;

        let mut out = Vec::with_capacity(height.min(256));
        let line = start_line.min(u32::MAX as usize) as u32;
        let Some(mut line) = folding.next_visible_line_at_or_after(line, total) else {
            return out;
        };

        while out.len() < height && (line as usize) < total_lines {
            out.push(line as usize);
            let next = line.saturating_add(1);
            let Some(next) = folding.next_visible_line_at_or_after(next, total) else {
                break;
            };
            line = next;
        }

        out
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

    pub(crate) fn next_visible_row_at_or_after(&self, row: usize) -> Option<usize> {
        let total_lines = self.buffer.len_lines().max(1);
        if row >= total_lines {
            return None;
        }

        let Some(folding) = self.folding.as_ref() else {
            return Some(row);
        };

        let total = total_lines.min(u32::MAX as usize) as u32;
        folding
            .next_visible_line_at_or_after(row.min(u32::MAX as usize) as u32, total)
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

    pub(crate) fn fold_toggle_at_cursor(&mut self, tab_size: u8) -> bool {
        let (row, col) = self.buffer.cursor();
        let cursor_line = row.min(u32::MAX as usize) as u32;
        let Some(state) = self.folding.as_mut() else {
            return false;
        };
        let Some(start_line) = state.target_start_line_for(cursor_line) else {
            return false;
        };

        let end_line = state.fold_end(start_line);
        let toggled = state.toggle(start_line);
        if !toggled {
            return false;
        }

        if state.is_folded(start_line)
            && end_line.is_some_and(|end| cursor_line > start_line && cursor_line <= end)
        {
            let target_row = start_line as usize;
            let len = self.buffer.line_grapheme_len(target_row);
            self.buffer.set_cursor(target_row, col.min(len));
            self.set_cursor_goal_col(col);
            self.buffer.update_selection_cursor(self.buffer.cursor());
        }

        viewport::clamp_and_follow(&mut self.viewport, &self.buffer, tab_size);
        true
    }

    pub(crate) fn fold_close_at_cursor(&mut self, tab_size: u8) -> bool {
        let (row, col) = self.buffer.cursor();
        let cursor_line = row.min(u32::MAX as usize) as u32;
        let Some(state) = self.folding.as_mut() else {
            return false;
        };
        let Some(start_line) = state.target_start_line_for(cursor_line) else {
            return false;
        };

        let end_line = state.fold_end(start_line);
        let changed = state.collapse(start_line);
        if !changed {
            return false;
        }

        if end_line.is_some_and(|end| cursor_line > start_line && cursor_line <= end) {
            let target_row = start_line as usize;
            let len = self.buffer.line_grapheme_len(target_row);
            self.buffer.set_cursor(target_row, col.min(len));
            self.set_cursor_goal_col(col);
            self.buffer.update_selection_cursor(self.buffer.cursor());
        }

        viewport::clamp_and_follow(&mut self.viewport, &self.buffer, tab_size);
        true
    }

    pub(crate) fn fold_open_at_cursor(&mut self, tab_size: u8) -> bool {
        let (row, _col) = self.buffer.cursor();
        let cursor_line = row.min(u32::MAX as usize) as u32;
        let Some(state) = self.folding.as_mut() else {
            return false;
        };
        let Some(start_line) = state.target_start_line_for(cursor_line) else {
            return false;
        };

        let changed = state.expand(start_line);
        if !changed {
            return false;
        }

        viewport::clamp_and_follow(&mut self.viewport, &self.buffer, tab_size);
        true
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

    pub(super) fn apply_syntax_edit(&mut self, op: &EditOp) {
        let Some(syntax) = self.syntax.as_mut() else {
            return;
        };
        let rope = self.buffer.rope();
        let delta = syntax.apply_edit(rope, op);

        let cache = self
            .syntax_highlight_cache
            .get_or_insert_with(|| AsyncSyntaxHighlightCache::new_for_rope(rope));

        if delta.reparsed || delta.input_edit.is_none() {
            cache.reset_for_rope(rope);
            return;
        }

        if let Some(edit) = delta.input_edit.as_ref() {
            cache.apply_edit_shape_shift(rope, edit);
        }
        cache.mark_dirty_from_changed_ranges(rope, &delta.changed_ranges);
    }

    pub(super) fn bump_version(&mut self) {
        self.edit_version = self.edit_version.saturating_add(1);
        self.syntax_highlight_pending_version = None;
    }

    pub(super) fn reparse_syntax(&mut self) {
        let Some(syntax) = self.syntax.as_mut() else {
            return;
        };
        syntax.reparse(self.buffer.rope());
        if let Some(cache) = self.syntax_highlight_cache.as_mut() {
            cache.reset_for_rope(self.buffer.rope());
        }
    }

    pub fn reload_from_content(&mut self, content: &str, config: &EditorConfig) {
        use crate::models::{EditHistory, TextBuffer};
        self.buffer = TextBuffer::from_text(content);
        self.history = EditHistory::new();
        self.dirty = false;
        self.edit_version = self.edit_version.saturating_add(1);
        self.last_edit_op_id = None;
        self.secondary_cursors.clear();
        self.snippet_session = None;
        self.disk_state = DiskState::ReloadedFromDisk { at: Instant::now() };
        self.syntax = self
            .path
            .as_ref()
            .and_then(|p| SyntaxDocument::for_path(p, self.buffer.rope()));
        self.syntax_highlight_cache = self
            .syntax
            .as_ref()
            .map(|_| AsyncSyntaxHighlightCache::new_for_rope(self.buffer.rope()));
        self.syntax_highlight_last_requested_version = u64::MAX;
        self.syntax_highlight_inflight_version = None;
        self.syntax_highlight_pending_version = None;
        self.inlay_hints = None;
        self.diagnostics = TabDiagnostics::default();
        self.clear_folding();
        viewport::clamp_and_follow(&mut self.viewport, &self.buffer, config.tab_size);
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

    fn is_folded(&self, start_line: u32) -> bool {
        self.collapsed.contains(&start_line)
    }

    fn fold_end(&self, start_line: u32) -> Option<u32> {
        self.fold_starts.get(&start_line).copied()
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
        if !self.fold_starts.contains_key(&start_line) {
            return false;
        }
        if !self.collapsed.insert(start_line) {
            self.collapsed.remove(&start_line);
        }
        self.hidden_ranges = Self::build_hidden_ranges(&self.collapsed, &self.fold_starts);
        true
    }

    fn collapse(&mut self, start_line: u32) -> bool {
        if !self.fold_starts.contains_key(&start_line) {
            return false;
        }
        let changed = self.collapsed.insert(start_line);
        if changed {
            self.hidden_ranges = Self::build_hidden_ranges(&self.collapsed, &self.fold_starts);
        }
        changed
    }

    fn expand(&mut self, start_line: u32) -> bool {
        let changed = self.collapsed.remove(&start_line);
        if changed {
            self.hidden_ranges = Self::build_hidden_ranges(&self.collapsed, &self.fold_starts);
        }
        changed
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

    pub fn close_active_tab(&mut self) -> bool {
        if self.tabs.is_empty() {
            return false;
        }

        let index = self.active.min(self.tabs.len().saturating_sub(1));
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        true
    }

    pub fn close_tab_at(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        } else if self.active > index {
            self.active = self.active.saturating_sub(1);
        }
        true
    }

    pub fn is_tab_dirty(&self, index: usize) -> bool {
        self.tabs.get(index).is_some_and(|t| t.dirty)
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
    pub panes: Vec<EditorPaneState>,
    pub open_paths_version: u64,
    next_tab_id: u64,
}

impl EditorState {
    pub fn new(config: EditorConfig) -> Self {
        Self {
            config,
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

    pub fn ensure_panes(&mut self, desired: usize) -> bool {
        let desired = desired.max(1);
        let current = self.panes.len();
        match desired.cmp(&current) {
            std::cmp::Ordering::Equal => false,
            std::cmp::Ordering::Less => {
                let dropped_has_paths = self
                    .panes
                    .iter()
                    .skip(desired)
                    .any(|pane| pane.tabs.iter().any(|tab| tab.path.is_some()));
                self.panes.truncate(desired);
                if dropped_has_paths {
                    self.open_paths_version = self.open_paths_version.saturating_add(1);
                }
                true
            }
            std::cmp::Ordering::Greater => {
                self.panes.reserve(desired - current);
                for _ in current..desired {
                    self.panes.push(EditorPaneState::new());
                }
                true
            }
        }
    }
}
