use rustc_hash::{FxHashMap, FxHashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::core::event::KeyCode;
use crate::core::Command;
use crate::kernel::language::{
    CompletionEntry, CompletionNormalizationSnapshot, CompletionRecord, CompletionResolveState,
    HoverModel, HoverSectionModel, SignatureHelpModel,
};
use crate::kernel::services::ports::lsp::position_at_char;
use crate::kernel::services::ports::{
    DirEntryInfo, EditorConfig, LspClientKey, LspCodeAction, LspPosition, LspPositionEncoding,
    LspServerCapabilities, LspServerKind,
};
use crate::kernel::{ListPanel, ListSelectionState, LocationItem, ProblemsState, SymbolItem};
use crate::models::{should_ignore, FileTree, FileTreeRow, LoadState, NodeId, NodeKind};

use super::command_line::CommandLineState;
use super::editor::{EditorState, EditorTabState, TabId};
use super::effect::Effect;
use super::file_finder::FileFinder;
use super::jumps::JumpHistory;
use super::lsp_registry::{client_key_for_path, is_lsp_source_path};
use super::lsp_status::LspServerStatus;
use super::search::SearchState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    Explorer,
    Editor,
    Overlay,
    CommandLine,
}

/// 居中 telescope 浮层承载的列表种类。条目 / 选择 / 滚动仍住在各自面板态里
/// （`ProblemsState` 等），这里只记录当前活动的是哪一种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Files,
    Search,
    Problems,
    CodeActions,
    Locations,
    Symbols,
}

#[derive(Debug, Clone, Default)]
pub struct EditorLayoutState {
    pub active_pane: usize,
}

#[derive(Debug, Clone)]
pub enum InputDialogKind {
    NewFile {
        parent_dir: PathBuf,
    },
    NewFolder {
        parent_dir: PathBuf,
    },
    ExplorerRename {
        from: PathBuf,
    },
    LspRename {
        path: PathBuf,
        position: LspPosition,
    },
    LspWorkspaceSymbols,
}

#[derive(Debug, Clone, Default)]
pub struct InputDialogState {
    pub visible: bool,
    pub title: String,
    pub value: String,
    pub cursor: usize,
    pub error: Option<String>,
    pub kind: Option<InputDialogKind>,
}

impl InputDialogState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// 居中浮层的可见性与当前种类。`None` 即不可见。
#[derive(Debug, Clone, Default)]
pub struct OverlayState {
    pub active: Option<OverlayKind>,
}

impl OverlayState {
    pub fn is_visible(&self) -> bool {
        self.active.is_some()
    }

    pub fn open(&mut self, kind: OverlayKind) -> bool {
        let changed = self.active != Some(kind);
        self.active = Some(kind);
        changed
    }

    pub fn close(&mut self) -> bool {
        let changed = self.active.is_some();
        self.active = None;
        changed
    }
}

/// 跳转到文件里的哪个位置。
#[derive(Debug, Clone, Copy)]
pub enum EditorTarget {
    ByteOffset(usize),
    /// 行列都从 0 数起。没有给列时去这一行的第一个非空白字符。
    Line {
        line: usize,
        column: Option<usize>,
    },
    /// 语言服务器给的行列；列的单位由服务器协商的编码决定。
    Lsp {
        line: u32,
        column: u32,
    },
}

#[derive(Debug, Clone)]
pub struct PendingEditorNavigation {
    pub pane: usize,
    pub path: PathBuf,
    pub target: EditorTarget,
}

/// 需要用户点头，或要等别的事做完才能做的事。
#[derive(Debug, Clone)]
pub enum PendingAction {
    /// 关掉标签页，没保存的修改一并丢掉。
    CloseTabs {
        pane: usize,
        tab_ids: Vec<TabId>,
    },
    /// 保存标签页，全部写完后接着做 `then`。
    SaveTabs {
        tab_ids: Vec<TabId>,
        /// 磁盘上的内容被别的程序改过也照样覆盖。
        overwrite: bool,
        then: Option<Box<PendingAction>>,
    },
    /// 用磁盘上的内容换掉标签页里的，没保存的修改一并丢掉。
    ReloadTab(TabId),
    Quit,
    Restart,
    DeletePath {
        path: PathBuf,
        is_dir: bool,
    },
    RenamePath {
        from: PathBuf,
        to: PathBuf,
        overwrite: bool,
    },
    CopyPath {
        from: PathBuf,
        to: PathBuf,
        overwrite: bool,
    },
}

/// 确认框里的一个选项。
#[derive(Debug, Clone)]
pub struct DialogChoice {
    pub key: KeyCode,
    pub label: &'static str,
    pub action: PendingAction,
}

/// 让用户选一件事来做；Esc 是什么都不做。
#[derive(Debug, Clone)]
pub struct ConfirmDialog {
    pub message: String,
    pub choices: Vec<DialogChoice>,
}

/// 写盘是异步的：等 `writing` 里的文件都写完，再做 `then`。
#[derive(Debug, Clone)]
pub struct AfterSave {
    pub writing: Vec<PathBuf>,
    pub tab_ids: Vec<TabId>,
    pub then: PendingAction,
}

/// 状态栏上短暂显示的一句话，用来告诉用户刚才的操作没有成功。
#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    pub shown_at: Instant,
}

#[derive(Debug, Clone)]
pub struct CompletionRequestContext {
    pub pane: usize,
    pub path: PathBuf,
    pub version: u64,
    pub normalization: CompletionNormalizationSnapshot,
}

#[derive(Debug, Clone, Default)]
pub struct CompletionPopupState {
    pub visible: bool,
    pub all_items: Vec<CompletionRecord>,
    /// 匹配当前前缀的候选，指向 `all_items`。
    pub visible_indices: Vec<usize>,
    pub selected: usize,
    pub selection_locked: bool,
    /// `visible_indices` 是按哪个前缀筛出来的；候选换了一批后为空。
    pub filtered_prefix: Option<String>,
    pub request: Option<CompletionRequestContext>,
    pub pending_request: Option<CompletionRequestContext>,
    pub is_incomplete: bool,
    pub resolve_inflight: Option<u64>,
    pub session_started_at: Option<Instant>,
}

impl CompletionPopupState {
    pub fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn index_of_id(&self, id: u64) -> Option<usize> {
        self.all_items.iter().position(|item| item.entry.id == id)
    }

    pub fn visible_record(&self, visible_idx: usize) -> Option<&CompletionRecord> {
        let item_idx = *self.visible_indices.get(visible_idx)?;
        self.all_items.get(item_idx)
    }

    pub fn selected_record(&self) -> Option<&CompletionRecord> {
        self.visible_record(self.selected.min(self.visible_len().saturating_sub(1)))
    }

    pub fn visible_item(&self, visible_idx: usize) -> Option<&CompletionEntry> {
        self.visible_record(visible_idx).map(|record| &record.entry)
    }

    pub fn selected_item(&self) -> Option<&CompletionEntry> {
        self.selected_record().map(|record| &record.entry)
    }

    /// 选中项的说明和附带编辑（例如自动 import）还没取过时，去取。
    pub(in crate::kernel) fn resolve_selected(&mut self) -> Option<Effect> {
        let visible_idx = self.selected.min(self.visible_len().saturating_sub(1));
        let item_idx = *self.visible_indices.get(visible_idx)?;
        let record = self.all_items.get_mut(item_idx)?;
        if record.entry.resolve_state != CompletionResolveState::Unresolved
            || self.resolve_inflight == Some(record.entry.id)
        {
            return None;
        }
        record.entry.resolve_state = CompletionResolveState::Resolving;
        self.resolve_inflight = Some(record.entry.id);
        Some(Effect::LspCompletionResolveRequest {
            item: Box::new(record.raw.clone()),
        })
    }

    pub fn is_active(&self) -> bool {
        self.visible
            || self.request.is_some()
            || self.pending_request.is_some()
            || !self.all_items.is_empty()
            || !self.visible_indices.is_empty()
    }

    pub fn close(&mut self) -> bool {
        if self.is_active() {
            *self = Self::default();
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone)]
pub struct SignatureHelpRequestContext {
    pub pane: usize,
    pub path: PathBuf,
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HoverPopupState {
    pub session: i32,
    /// 该位置的诊断全文；行尾放不下时在这里看。
    pub problems: Option<String>,
    pub model: Option<HoverModel>,
    pub implementation_preview: Option<HoverSectionModel>,
    pub definition_preview: Option<HoverSectionModel>,
}

impl HoverPopupState {
    pub fn is_active(&self) -> bool {
        self.problems.is_some()
            || self.model.is_some()
            || self.implementation_preview.is_some()
            || self.definition_preview.is_some()
    }

    pub fn clear(&mut self) -> bool {
        let was_active = self.is_active();
        *self = Self::default();
        was_active
    }

    pub fn display_text(&self) -> Option<String> {
        let base = self
            .model
            .as_ref()
            .map(HoverModel::to_display_text)
            .unwrap_or_default();
        let definition = self
            .definition_preview
            .as_ref()
            .map(HoverSectionModel::to_display_text)
            .unwrap_or_default();
        let implementation = self
            .implementation_preview
            .as_ref()
            .map(HoverSectionModel::to_display_text)
            .unwrap_or_default();

        let mut sections = Vec::with_capacity(4);
        sections.extend(self.problems.clone());
        if !base.trim().is_empty() {
            sections.push(base);
        }
        if !definition.trim().is_empty() {
            sections.push(definition);
        }
        if !implementation.trim().is_empty() {
            sections.push(implementation);
        }

        match sections.len() {
            0 => None,
            1 => sections.into_iter().next(),
            _ => Some(sections.join("\n\n---\n\n")),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SignatureHelpPopupState {
    pub visible: bool,
    pub model: Option<SignatureHelpModel>,
    pub request: Option<SignatureHelpRequestContext>,
}

impl SignatureHelpPopupState {
    pub fn is_active(&self) -> bool {
        self.visible || self.model.is_some() || self.request.is_some()
    }

    pub fn close(&mut self) -> bool {
        let was_active = self.is_active();
        *self = Self::default();
        was_active
    }

    pub fn display_text(&self) -> Option<String> {
        if !self.visible {
            return None;
        }

        let text = self.model.as_ref()?.to_display_text();
        let text = text.trim();
        if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuRequest {
    Explorer { tree_row: Option<usize> },
    Tab { pane: usize, index: usize },
    TabBar { pane: usize },
    EditorArea { pane: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabMenuAction {
    Close,
    CloseOthers,
    CloseToRight,
    CloseAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplorerMenuAction {
    NewFile,
    NewFolder,
    Rename,
    Delete,
    CopyPath,
    CopyRelativePath,
    Cut,
    Copy,
    Paste,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuAction {
    RunCommand(Command),
    Tab(TabMenuAction),
    Explorer(ExplorerMenuAction),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuEntryKind {
    Action(ContextMenuAction),
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuEntry {
    pub label: &'static str,
    pub kind: ContextMenuEntryKind,
    pub enabled: bool,
}

impl ContextMenuEntry {
    pub fn action(label: &'static str, action: ContextMenuAction) -> Self {
        Self {
            label,
            kind: ContextMenuEntryKind::Action(action),
            enabled: true,
        }
    }

    pub fn disabled_action(label: &'static str, action: ContextMenuAction) -> Self {
        Self {
            label,
            kind: ContextMenuEntryKind::Action(action),
            enabled: false,
        }
    }

    pub fn separator() -> Self {
        Self {
            label: "",
            kind: ContextMenuEntryKind::Separator,
            enabled: false,
        }
    }

    pub fn is_selectable(&self) -> bool {
        self.enabled && matches!(self.kind, ContextMenuEntryKind::Action(_))
    }

    pub fn enabled_action(&self) -> Option<&ContextMenuAction> {
        match (&self.kind, self.enabled) {
            (ContextMenuEntryKind::Action(action), true) => Some(action),
            _ => None,
        }
    }

    pub fn is_separator(&self) -> bool {
        matches!(self.kind, ContextMenuEntryKind::Separator)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContextMenuState {
    pub visible: bool,
    pub anchor: (u16, u16),
    pub selected: usize,
    pub items: Vec<ContextMenuEntry>,
    pub request: Option<ContextMenuRequest>,
}

#[derive(Debug, Clone)]
pub struct UiState {
    pub sidebar_visible: bool,
    pub outline_visible: bool,
    pub sidebar_width: Option<u16>,
    pub overlay: OverlayState,
    pub focus: FocusTarget,
    pub editor_layout: EditorLayoutState,
    pub command_line: CommandLineState,
    pub input_dialog: InputDialogState,
    pub context_menu: ContextMenuState,
    pub pending_editor_nav: Option<PendingEditorNavigation>,
    pub should_quit: bool,
    pub hovered_tab: Option<(usize, usize)>,
    pub confirm_dialog: Option<ConfirmDialog>,
    pub after_save: Option<AfterSave>,
    pub notice: Option<Notice>,
    pub hover: HoverPopupState,
    pub signature_help: SignatureHelpPopupState,
    pub completion: CompletionPopupState,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            sidebar_visible: true,
            outline_visible: true,
            sidebar_width: None,
            overlay: OverlayState::default(),
            focus: FocusTarget::Editor,
            editor_layout: EditorLayoutState::default(),
            command_line: CommandLineState::default(),
            input_dialog: InputDialogState::default(),
            context_menu: ContextMenuState::default(),
            pending_editor_nav: None,
            should_quit: false,
            hovered_tab: None,
            confirm_dialog: None,
            after_save: None,
            notice: None,
            hover: HoverPopupState::default(),
            signature_help: SignatureHelpPopupState::default(),
            completion: CompletionPopupState::default(),
        }
    }
}

#[derive(Debug)]
pub struct AppState {
    pub workspace_root: PathBuf,
    pub ui: UiState,
    pub lsp: LspState,
    pub explorer: ExplorerState,
    pub search: SearchState,
    pub file_finder: FileFinder,
    pub jumps: JumpHistory,
    pub editor: EditorState,
    pub problems: ProblemsState,
    pub code_actions: ListSelectionState<LspCodeAction>,
    pub locations: ListSelectionState<LocationItem>,
    pub symbols: ListSelectionState<SymbolItem>,
}

impl AppState {
    pub fn new(workspace_root: PathBuf, file_tree: FileTree, editor_config: EditorConfig) -> Self {
        let editor = EditorState::new(editor_config);
        Self {
            workspace_root,
            ui: UiState::default(),
            lsp: LspState::default(),
            explorer: ExplorerState::new(file_tree),
            search: SearchState::default(),
            file_finder: FileFinder::default(),
            jumps: JumpHistory::default(),
            editor,
            problems: ProblemsState::default(),
            code_actions: ListSelectionState::default(),
            locations: ListSelectionState::default(),
            symbols: ListSelectionState::default(),
        }
    }

    /// 当前标签页；没打开文件时没有。
    pub fn active_tab(&self) -> Option<&EditorTabState> {
        self.editor
            .pane(self.ui.editor_layout.active_pane)?
            .active_tab()
    }

    /// `path` 在工作区里面；根目录本身不算。
    pub fn is_workspace_entry(&self, path: &Path) -> bool {
        path != self.workspace_root && path.starts_with(&self.workspace_root)
    }

    /// 给人看的路径：工作区里的省去根目录。
    pub fn relative_label(&self, path: &Path) -> String {
        path.strip_prefix(&self.workspace_root)
            .ok()
            .filter(|relative| !relative.as_os_str().is_empty())
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }

    /// `path` 归哪个语言服务器管。
    pub fn lsp_client_key(&self, path: &Path) -> Option<LspClientKey> {
        client_key_for_path(&self.workspace_root, path).map(|(_, key)| key)
    }

    /// 语言服务器还没就绪时没有。
    pub fn lsp_capabilities(&self, path: &Path) -> Option<&LspServerCapabilities> {
        self.lsp
            .server_capabilities
            .get(&self.lsp_client_key(path)?)
    }

    pub fn lsp_position_encoding(&self, path: &Path) -> LspPositionEncoding {
        self.lsp_capabilities(path)
            .map(|capabilities| capabilities.position_encoding)
            .unwrap_or_default()
    }

    /// 在 `pos` 处问悬停说明时要发的位置；服务器不支持，或那里是字符串、注释时没有。
    pub fn hover_position(&self, tab: &EditorTabState, pos: (usize, usize)) -> Option<LspPosition> {
        let path = tab
            .path
            .as_deref()
            .filter(|path| is_lsp_source_path(path))?;
        let char_offset = tab.buffer.pos_to_char(pos);
        let supported = self.lsp_capabilities(path).is_none_or(|c| c.hover);
        if !supported || tab.is_in_string_or_comment_at_char(char_offset) {
            return None;
        }
        let encoding = self.lsp_position_encoding(path);
        Some(position_at_char(tab.buffer.rope(), char_offset, encoding))
    }

    pub fn overlay_list(&self, kind: OverlayKind) -> &dyn ListPanel {
        match kind {
            OverlayKind::Problems => self.problems.list(),
            OverlayKind::CodeActions => &self.code_actions,
            OverlayKind::Locations => &self.locations,
            OverlayKind::Symbols => &self.symbols,
            OverlayKind::Search => &self.search.list,
            OverlayKind::Files => &self.file_finder.list,
        }
    }

    pub(in crate::kernel) fn overlay_list_mut(&mut self, kind: OverlayKind) -> &mut dyn ListPanel {
        match kind {
            OverlayKind::Problems => self.problems.list_mut(),
            OverlayKind::CodeActions => &mut self.code_actions,
            OverlayKind::Locations => &mut self.locations,
            OverlayKind::Symbols => &mut self.symbols,
            OverlayKind::Search => &mut self.search.list,
            OverlayKind::Files => &mut self.file_finder.list,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LspState {
    pub server_capabilities: FxHashMap<LspClientKey, LspServerCapabilities>,
    pub server_status: FxHashMap<LspClientKey, LspServerStatus>,
}

impl LspState {
    pub(in crate::kernel) fn server_status_mut(
        &mut self,
        server: LspServerKind,
        root: PathBuf,
    ) -> &mut LspServerStatus {
        self.server_status
            .entry(LspClientKey { server, root })
            .or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerClipboardMode {
    Cut,
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerClipboardPayload {
    pub path: PathBuf,
    pub is_dir: bool,
    pub mode: ExplorerClipboardMode,
}

pub struct ExplorerState {
    tree: FileTree,
    pub view_height: usize,
    pub scroll_offset: usize,
    pub rows: Vec<FileTreeRow>,
    index_by_id: FxHashMap<NodeId, usize>,
    last_click: Option<(Instant, NodeId)>,
    clipboard: Option<ExplorerClipboardPayload>,
}

impl std::fmt::Debug for ExplorerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExplorerState")
            .field("scroll_offset", &self.scroll_offset)
            .field("rows_len", &self.rows.len())
            .field("selected", &self.tree.selected())
            .field("clipboard", &self.clipboard)
            .finish()
    }
}

impl ExplorerState {
    const DOUBLE_CLICK_MS: u64 = 300;

    pub fn new(tree: FileTree) -> Self {
        let mut state = Self {
            tree,
            view_height: 10,
            scroll_offset: 0,
            rows: Vec::new(),
            index_by_id: FxHashMap::default(),
            last_click: None,
            clipboard: None,
        };
        state.refresh_rows();
        state
    }

    pub fn clipboard(&self) -> Option<&ExplorerClipboardPayload> {
        self.clipboard.as_ref()
    }

    pub fn set_clipboard(
        &mut self,
        path: PathBuf,
        is_dir: bool,
        mode: ExplorerClipboardMode,
    ) -> bool {
        let next = Some(ExplorerClipboardPayload { path, is_dir, mode });
        if self.clipboard == next {
            return false;
        }
        self.clipboard = next;
        true
    }

    pub fn clear_clipboard_if_deleted_path(&mut self, path: &Path) -> bool {
        let should_clear = self.clipboard.as_ref().is_some_and(|payload| {
            payload.path.as_path() == path || payload.path.starts_with(path)
        });
        if should_clear {
            self.clipboard = None;
        }
        should_clear
    }

    pub fn clear_clipboard_if_cut_source_renamed(&mut self, from: &Path) -> bool {
        let should_clear = self.clipboard.as_ref().is_some_and(|payload| {
            payload.mode == ExplorerClipboardMode::Cut
                && (payload.path.as_path() == from || payload.path.starts_with(from))
        });
        if should_clear {
            self.clipboard = None;
        }
        should_clear
    }

    pub fn selected(&self) -> Option<NodeId> {
        self.tree.selected()
    }

    pub fn root_id(&self) -> NodeId {
        self.tree.root()
    }

    pub fn set_view_height(&mut self, height: usize) -> bool {
        let height = height.max(1);
        if self.view_height == height {
            return false;
        }
        self.view_height = height;

        if let Some(selected) = self.tree.selected() {
            if let Some(index) = self.index_by_id.get(&selected).copied() {
                self.keep_row_visible(index);
            }
        } else {
            self.clamp_scroll();
        }

        true
    }

    pub fn move_selection(&mut self, delta: isize) -> bool {
        if self.rows.is_empty() || delta == 0 {
            return false;
        }

        let current_index = match self
            .tree
            .selected()
            .and_then(|id| self.index_by_id.get(&id).copied())
        {
            Some(index) => index,
            None => {
                let new_index = if delta < 0 { self.rows.len() - 1 } else { 0 };
                let new_id = self.rows[new_index].id;
                self.tree.set_selected(Some(new_id));
                self.keep_row_visible(new_index);
                return true;
            }
        };

        let new_index = if delta < 0 {
            current_index.saturating_sub((-delta) as usize)
        } else {
            (current_index + delta as usize).min(self.rows.len() - 1)
        };

        if new_index == current_index {
            return false;
        }

        let new_id = self.rows[new_index].id;
        self.tree.set_selected(Some(new_id));
        self.keep_row_visible(new_index);
        true
    }

    pub fn scroll(&mut self, delta: isize) -> bool {
        if self.rows.is_empty() || delta == 0 {
            return false;
        }

        let max_scroll = self.rows.len().saturating_sub(self.view_height.max(1));
        let prev = self.scroll_offset;

        if delta > 0 {
            self.scroll_offset = (self.scroll_offset + delta as usize).min(max_scroll);
        } else {
            self.scroll_offset = self.scroll_offset.saturating_sub((-delta) as usize);
        }

        self.scroll_offset != prev
    }

    pub fn activate_selected(&mut self) -> (bool, Vec<Effect>) {
        let Some(id) = self.tree.selected() else {
            return (false, Vec::new());
        };

        if self.tree.is_dir(id) {
            return self.toggle_dir(id);
        }

        let open = self.tree.full_path(id).map(Effect::LoadFile);
        (false, open.into_iter().collect())
    }

    pub fn collapse_selected(&mut self) -> bool {
        let Some(id) = self.tree.selected() else {
            return false;
        };
        if self.tree.is_dir(id) && self.tree.is_expanded(id) {
            self.tree.collapse(id);
            self.refresh_rows();
            return true;
        }
        false
    }

    pub fn click_row(&mut self, row: usize, now: Instant) -> (bool, Vec<Effect>) {
        if row >= self.rows.len() {
            return (false, Vec::new());
        }

        let node_id = self.rows[row].id;

        let is_double_click = self
            .last_click
            .map(|(last_time, last_id)| {
                last_id == node_id
                    && now.duration_since(last_time).as_millis() as u64 <= Self::DOUBLE_CLICK_MS
            })
            .unwrap_or(false);

        if is_double_click {
            self.last_click = None;
            if self.tree.is_dir(node_id) {
                return self.toggle_dir(node_id);
            }
            let open = self.tree.full_path(node_id).map(Effect::LoadFile);
            return (false, open.into_iter().collect());
        }

        self.last_click = Some((now, node_id));

        let prev_selected = self.tree.selected();
        self.tree.set_selected(Some(node_id));
        if let Some(index) = self.index_by_id.get(&node_id).copied() {
            self.keep_row_visible(index);
        }

        (prev_selected != Some(node_id), Vec::new())
    }

    pub fn select_row(&mut self, row: usize) -> bool {
        if row >= self.rows.len() {
            return false;
        }

        let node_id = self.rows[row].id;
        let prev_selected = self.tree.selected();
        self.tree.set_selected(Some(node_id));
        if let Some(index) = self.index_by_id.get(&node_id).copied() {
            self.keep_row_visible(index);
        }
        prev_selected != Some(node_id)
    }

    pub fn path_and_kind_for(&self, id: NodeId) -> Option<(PathBuf, bool)> {
        let path = self.tree.full_path(id)?;
        Some((path, self.tree.is_dir(id)))
    }

    pub fn node_id_for_path(&self, path: &Path) -> Option<NodeId> {
        self.tree.find_node_by_path(path)
    }

    pub fn selected_create_parent_dir(&self) -> PathBuf {
        let root = self.tree.absolute_root().to_path_buf();
        let Some(id) = self.tree.selected() else {
            return root;
        };

        let Some((path, is_dir)) = self.path_and_kind_for(id) else {
            return root;
        };
        if is_dir {
            return path;
        }
        path.parent().unwrap_or(&root).to_path_buf()
    }

    pub fn selected_path_and_kind(&self) -> Option<(PathBuf, bool)> {
        let id = self.tree.selected()?;
        self.path_and_kind_for(id)
    }

    pub fn apply_path_created(&mut self, path: PathBuf, is_dir: bool) -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        let Some(name) = path.file_name() else {
            return false;
        };
        if should_ignore(&name.to_string_lossy()) {
            return false;
        }

        let Some(parent_id) = self.tree.find_node_by_path(parent) else {
            return false;
        };
        let kind = if is_dir {
            NodeKind::Dir
        } else {
            NodeKind::File
        };
        let added = self
            .tree
            .insert_child(parent_id, name.to_os_string(), kind)
            .is_some();
        if added {
            self.refresh_rows();
        }
        added
    }

    pub fn apply_path_deleted(&mut self, path: PathBuf) -> bool {
        let Some(id) = self.tree.find_node_by_path(&path) else {
            return false;
        };
        let deleted = self.tree.delete(id);
        if deleted {
            self.refresh_rows();
        }
        deleted
    }

    pub fn apply_path_renamed(&mut self, from: PathBuf, to: PathBuf) -> bool {
        if from == to {
            return false;
        }

        let Some(id) = self.tree.find_node_by_path(&from) else {
            return false;
        };
        let is_dir = self.tree.is_dir(id);

        // 目标原来就在，说明它被覆盖了。
        if let Some(overwritten) = self.tree.find_node_by_path(&to) {
            self.tree.delete(overwritten);
        }
        let new_parent = to.parent().and_then(|dir| self.tree.find_node_by_path(dir));
        if let (Some(new_parent), Some(name)) = (new_parent, to.file_name()) {
            if self.tree.move_to(id, new_parent, name.to_os_string()) {
                self.refresh_rows();
                return true;
            }
        }

        let deleted = self.apply_path_deleted(from);
        let created = self.apply_path_created(to, is_dir);
        deleted || created
    }

    pub fn apply_dir_loaded(&mut self, path: PathBuf, entries: Vec<DirEntryInfo>) -> bool {
        let Some(node_id) = self.tree.find_node_by_path(&path) else {
            return false;
        };

        let names: FxHashSet<&OsStr> = entries.iter().map(|e| OsStr::new(&e.name)).collect();
        self.tree
            .retain_children(node_id, |name| names.contains(name.as_os_str()));
        for entry in entries {
            let kind = if entry.is_dir {
                NodeKind::Dir
            } else {
                NodeKind::File
            };
            self.tree.insert_child(node_id, entry.name.into(), kind);
        }

        self.tree.set_load_state(node_id, LoadState::Loaded);
        self.refresh_rows();
        true
    }

    pub fn apply_dir_load_error(&mut self, path: PathBuf) -> bool {
        let Some(node_id) = self.tree.find_node_by_path(&path) else {
            return false;
        };

        self.tree.set_load_state(node_id, LoadState::NotLoaded);
        self.tree.collapse(node_id);
        self.refresh_rows();
        true
    }

    pub fn request_dir_reload(&mut self, path: PathBuf) -> (bool, Vec<Effect>) {
        let Some(node_id) = self.tree.find_node_by_path(&path) else {
            return (false, Vec::new());
        };
        if !self.tree.is_dir(node_id) {
            return (false, Vec::new());
        }

        match self.tree.load_state(node_id) {
            Some(LoadState::Loaded) => {
                self.tree.set_load_state(node_id, LoadState::Loading);
                self.refresh_rows();
                (true, vec![Effect::LoadDir(path)])
            }
            Some(LoadState::Loading) | Some(LoadState::NotLoaded) | None => (false, Vec::new()),
        }
    }

    fn toggle_dir(&mut self, id: NodeId) -> (bool, Vec<Effect>) {
        if self.tree.is_expanded(id) {
            self.tree.collapse(id);
            self.refresh_rows();
            return (true, Vec::new());
        }

        match self.tree.load_state(id) {
            Some(LoadState::NotLoaded) => {
                self.tree.set_load_state(id, LoadState::Loading);
                self.tree.expand(id);
                self.refresh_rows();
                let load = self.tree.full_path(id).map(Effect::LoadDir);
                (true, load.into_iter().collect())
            }
            Some(LoadState::Loading) => (false, Vec::new()),
            Some(LoadState::Loaded) | None => {
                self.tree.expand(id);
                self.refresh_rows();
                (true, Vec::new())
            }
        }
    }

    fn refresh_rows(&mut self) {
        self.rows = self.tree.flatten_for_view();

        self.index_by_id.clear();
        self.index_by_id.reserve(self.rows.len());
        for (i, row) in self.rows.iter().enumerate() {
            self.index_by_id.insert(row.id, i);
        }

        self.clamp_scroll();
    }

    fn clamp_scroll(&mut self) {
        let view_height = self.view_height.max(1);
        let max_scroll = self.rows.len().saturating_sub(view_height);
        self.scroll_offset = self.scroll_offset.min(max_scroll);
    }

    fn keep_row_visible(&mut self, row_index: usize) {
        let view_height = self.view_height.max(1);

        if row_index < self.scroll_offset {
            self.scroll_offset = row_index;
            self.clamp_scroll();
            return;
        }

        if row_index >= self.scroll_offset + view_height {
            self.scroll_offset = row_index.saturating_sub(view_height - 1);
        }

        self.clamp_scroll();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/state.rs"]
mod tests;
