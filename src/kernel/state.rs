use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::core::event::KeyCode;
use crate::core::Command;
use crate::kernel::completion::CompletionItem;
use crate::kernel::services::ports::lsp::position_at_char;
use crate::kernel::services::ports::{
    Commit, DirEntryInfo, EditorConfig, FoundLine, LspClientKey, LspCodeAction, LspPosition,
    LspPositionEncoding, LspServerCapabilities, LspServerKind,
};
use crate::kernel::{ListPanel, ListSelectionState, LocationItem, ProblemsState, SymbolItem};
use crate::models::{
    should_ignore, FileTree, FileTreeRow, LoadState, Match, Matcher, NodeId, NodeKind,
};

use super::command_line::CommandLineState;
use super::editor::{EditorState, EditorTabState, TabId};
use super::effect::Effect;
use super::ex::Substitute;
use super::file_finder::FileFinder;
use super::jumps::JumpHistory;
use super::lsp_registry::{is_lsp_source_path, ProjectRoots};
use super::lsp_status::LspServerStatus;
use super::notes::{CitedCommit, Notes, Place};
use super::search::SearchState;
use super::store::{SubstituteAnswer, Substituting};
use super::symbol_card::{SymbolCard, TypeNote, Usages};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    Explorer,
    Editor,
    Overlay,
    CommandLine,
    NoteBar,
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
    Notes,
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
#[derive(Debug, Clone)]
pub enum EditorTarget {
    ByteOffset(usize),
    Found(Box<FoundPlace>),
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

/// 搜索时在磁盘上的文件里找到的一处。文件后来可能改过，跳过去之前要重新找。
#[derive(Debug, Clone)]
pub struct FoundPlace {
    pub matcher: Matcher,
    pub found: FoundLine,
    /// 当时是这个文件里的第几处，一共几处。
    pub index: usize,
    pub count: usize,
}

impl FoundPlace {
    /// 这一处现在在 `text` 的哪个字节。
    pub fn locate(&self, text: &str) -> usize {
        let now: Vec<Match> = self.matcher.find(text).collect();
        let is_same = |at: &&Match| FoundLine::new(text, **at).text == self.found.text;
        let distance = |at: &&Match| at.line.abs_diff(self.found.at.line);
        // 一处不多一处不少，那就还是第几处；同一行在别处也有时，光看内容分不清。
        let nth = now.get(self.index).filter(|_| now.len() == self.count);
        let place = nth
            .filter(is_same)
            .or_else(|| now.iter().filter(is_same).min_by_key(distance))
            .or(nth)
            .or_else(|| now.iter().min_by_key(distance));
        place.map_or(self.found.at.start, |at| at.start)
    }
}

#[derive(Debug, Clone)]
pub struct PendingEditorNavigation {
    pub path: PathBuf,
    pub target: EditorTarget,
}

/// 需要用户点头，或要等别的事做完才能做的事。
#[derive(Debug, Clone)]
pub enum PendingAction {
    /// 关掉标签页，没保存的修改一并丢掉。
    CloseTabs {
        tab_ids: Vec<TabId>,
    },
    /// 保存标签页，全部写完后接着做 `then`。
    SaveTabs {
        tab_ids: Vec<TabId>,
        /// 其中这些，磁盘上的内容被别的程序改过也照样覆盖。
        overwrite: Vec<TabId>,
        then: Option<Box<PendingAction>>,
    },
    /// 用磁盘上的内容换掉标签页里的，没保存的修改一并丢掉。
    ReloadTab(TabId),
    /// `:s/…/…/c` 问到的这一处换不换。
    Substitute(SubstituteAnswer),
    Quit,
    Restart,
    ClearNotes,
    DeletePath {
        path: PathBuf,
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
#[derive(Debug, Clone, Default)]
pub struct AfterSave {
    pub writing: Vec<PathBuf>,
    /// 被别的程序改过，没有写进去的。
    pub refused: Vec<TabId>,
    pub then: Option<PendingAction>,
}

/// 状态栏上短暂显示的一句话，用来告诉用户刚才的操作没有成功。
#[derive(Debug, Clone)]
pub struct Notice {
    pub text: String,
    /// 没办成的事用醒目的颜色。
    pub is_error: bool,
    pub shown_at: Instant,
}

/// 弹窗是替哪个文件向语言服务器要的；结果回来时据此判断是否还适用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupRequest {
    pub path: PathBuf,
    pub version: u64,
}

impl PopupRequest {
    /// 那个文件，前提是它还显示着。
    pub fn tab<'a>(&self, editor: &'a EditorState) -> Option<&'a EditorTabState> {
        let tab = editor.pane.active_tab()?;
        (tab.path.as_ref() == Some(&self.path)).then_some(tab)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CompletionPopupState {
    pub visible: bool,
    pub all_items: Vec<CompletionItem>,
    /// 匹配当前前缀的候选，指向 `all_items`。
    pub visible_indices: Vec<usize>,
    pub selected: usize,
    pub selection_locked: bool,
    /// `visible_indices` 是按哪个前缀筛出来的；候选换了一批后为空。
    pub filtered_prefix: Option<String>,
    pub request: Option<PopupRequest>,
    pub pending_request: Option<PopupRequest>,
    pub is_incomplete: bool,
    pub session_started_at: Option<Instant>,
}

impl CompletionPopupState {
    pub fn visible_len(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn visible_item(&self, visible_idx: usize) -> Option<&CompletionItem> {
        self.all_items.get(*self.visible_indices.get(visible_idx)?)
    }

    pub fn selected_item(&self) -> Option<&CompletionItem> {
        self.visible_item(self.selected)
    }

    /// 选中项的说明和附带编辑（例如自动 import）还没取过时，去取。
    pub(in crate::kernel) fn resolve_selected(&mut self) -> Option<Effect> {
        let path = &self.request.as_ref()?.path;
        let item_idx = *self.visible_indices.get(self.selected)?;
        let item = self.all_items.get_mut(item_idx)?;
        if !std::mem::take(&mut item.needs_resolve) {
            return None;
        }
        Some(Effect::LspCompletionResolveRequest {
            path: path.clone(),
            item: Box::new(item.raw.clone()),
        })
    }

    pub fn is_active(&self) -> bool {
        self.visible
            || self.request.is_some()
            || self.pending_request.is_some()
            || !self.all_items.is_empty()
    }

    pub fn close(&mut self) -> bool {
        let was_active = self.is_active();
        *self = Self::default();
        was_active
    }
}

/// 悬浮窗里由语言服务器提供的几段内容，各自分开返回。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverSection {
    Description,
    Definition,
    Implementation,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HoverPopupState {
    pub session: i32,
    /// 该位置的诊断全文；行尾放不下时在这里看。
    pub problems: Option<String>,
    pub description: Option<String>,
    pub definition: Option<String>,
    pub implementation: Option<String>,
    /// 服务器说明里的代码部分和文字部分。
    pub code: Option<String>,
    pub docs: Option<String>,
    /// 有它的时候，`definition` 就没有。
    pub card: Option<SymbolCard>,
    /// 声明里提到的各种类型，按出现的顺序。
    pub types: BTreeMap<usize, Vec<TypeNote>>,
    pub usages: Option<Usages>,
    /// 用在哪里还没查到，窗口可能还会变长。
    pub awaits_usages: bool,
    /// 是点了哪个名字来的；鼠标直接停上去的没有。
    pub name: Option<String>,
    /// 一路点过来的各层，由外到内。
    pub trail: Vec<HoverPopupState>,
    /// 最外面那层是哪一次悬停。
    pub root: i32,
    /// 刚点了这个名字，说明到了才换过去。
    pub following: Option<String>,
    /// 是退回来的：里面几层晚到的答复不是给它的。
    pub is_restored: bool,
}

impl HoverPopupState {
    pub fn is_active(&self) -> bool {
        self.sections().next().is_some() || self.card.is_some()
    }

    pub fn clear(&mut self) -> bool {
        let was_active = self.is_active();
        *self = Self::default();
        was_active
    }

    /// 收到第 `session` 次悬停的答复：旧的不要；是新的一次，就从头开始，或者往里走一层。
    pub fn update(&mut self, session: i32, update: impl FnOnce(&mut Self)) -> bool {
        if session < self.session || (self.is_restored && session == self.session) {
            return false;
        }
        if session == self.session {
            let before = self.clone();
            update(self);
            return *self != before;
        }
        let mut next = Self {
            session,
            root: session,
            ..Default::default()
        };
        update(&mut next);
        match self.following.take() {
            Some(name) => {
                // 什么都没问到，留在原来那层。
                if !next.is_active() {
                    self.following = Some(name);
                    return false;
                }
                let mut from = std::mem::take(self);
                next.root = from.root;
                next.trail = std::mem::take(&mut from.trail);
                next.trail.push(from);
                next.name = Some(name);
            }
            // 这里的诊断还没消失。
            None => next.problems = self.problems.take(),
        }
        *self = next;
        true
    }

    /// 退回到第 `depth` 层，从 0 数起。
    pub fn go_back(&mut self, depth: usize) -> bool {
        if depth >= self.trail.len() {
            return false;
        }
        let mut trail = std::mem::take(&mut self.trail);
        trail.truncate(depth + 1);
        let Some(mut level) = trail.pop() else {
            return false;
        };
        level.trail = trail;
        level.session = self.session;
        level.is_restored = true;
        level.awaits_usages = false;
        *self = level;
        true
    }

    /// 这一层说的是哪个符号。
    pub fn title(&self) -> &str {
        let card = self.card.as_ref().map(|card| card.name.as_str());
        self.name.as_deref().or(card).unwrap_or_default()
    }

    /// 依次显示的各段内容。
    fn sections(&self) -> impl Iterator<Item = &str> {
        [
            &self.problems,
            &self.description,
            &self.definition,
            &self.implementation,
        ]
        .into_iter()
        .filter_map(|section| section.as_deref())
    }

    pub fn display_text(&self) -> Option<String> {
        let sections: Vec<&str> = self.sections().collect();
        (!sections.is_empty()).then(|| sections.join("\n\n---\n\n"))
    }
}

#[derive(Debug, Clone, Default)]
pub struct SignatureHelpPopupState {
    /// 服务器还没回答时为空，这时不显示。
    pub text: Option<String>,
    pub request: Option<PopupRequest>,
}

impl SignatureHelpPopupState {
    pub fn is_active(&self) -> bool {
        self.text.is_some() || self.request.is_some()
    }

    pub fn close(&mut self) -> bool {
        let was_active = self.is_active();
        *self = Self::default();
        was_active
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuRequest {
    Explorer { tree_row: Option<usize> },
    Tab { tab: TabId },
    TabBar,
    EditorArea,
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
    pub command_line: CommandLineState,
    /// 命令行里执行过的，从旧到新。
    pub command_history: Vec<String>,
    /// 上一次执行的 vim 命令，`@:` 重复它。
    pub last_ex_line: Option<String>,
    pub last_substitute: Option<Substitute>,
    pub substituting: Option<Substituting>,
    pub input_dialog: InputDialogState,
    pub context_menu: ContextMenuState,
    pub pending_editor_nav: Option<PendingEditorNavigation>,
    pub should_quit: bool,
    pub confirm_dialog: Option<ConfirmDialog>,
    pub after_save: AfterSave,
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
            command_line: CommandLineState::default(),
            command_history: Vec::new(),
            last_ex_line: None,
            last_substitute: None,
            substituting: None,
            input_dialog: InputDialogState::default(),
            context_menu: ContextMenuState::default(),
            pending_editor_nav: None,
            should_quit: false,
            confirm_dialog: None,
            after_save: AfterSave::default(),
            notice: None,
            hover: HoverPopupState::default(),
            signature_help: SignatureHelpPopupState::default(),
            completion: CompletionPopupState::default(),
        }
    }
}

/// 正在看历史上的某次提交。工作区是它的一份拷贝，只能看，不能改。
#[derive(Debug, Clone)]
pub struct Viewing {
    pub commit: Commit,
    /// 原来的工作区。
    pub workspace: PathBuf,
}

#[derive(Debug)]
pub struct AppState {
    pub workspace_root: PathBuf,
    /// 平时没有。
    pub viewing: Option<Viewing>,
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
    /// `symbols` 是在整个工作区里找的，不是当前文件的。
    pub symbols_are_global: bool,
    pub notes: Notes,
}

/// `from` 改名成 `to` 之后，`path` 叫什么；不在 `from` 里面就不受影响。
pub(super) fn renamed_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    // `join("")` 会多出一个结尾的斜杠。
    Some(match rest.as_os_str().is_empty() {
        true => to.to_path_buf(),
        false => to.join(rest),
    })
}

impl AppState {
    pub fn new(workspace_root: PathBuf, file_tree: FileTree, editor_config: EditorConfig) -> Self {
        let editor = EditorState::new(editor_config);
        Self {
            workspace_root,
            viewing: None,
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
            symbols_are_global: false,
            notes: Notes::default(),
        }
    }

    /// 当前标签页；没打开文件时没有。
    pub fn active_tab(&self) -> Option<&EditorTabState> {
        self.editor.pane.active_tab()
    }

    /// 把 `from` 改名成 `to`，会顶掉哪个还没保存的标签页。
    pub fn unsaved_in_the_way(&self, from: &Path, to: &Path) -> Option<&Path> {
        let tabs = || self.editor.pane.tabs.iter();
        let moved = |tab: &EditorTabState| renamed_path(tab.path.as_deref()?, from, to);
        let taken: Vec<PathBuf> = tabs().filter_map(moved).collect();
        let mut unsaved = tabs().filter(|tab| tab.dirty && moved(tab).is_none());
        unsaved.find_map(|tab| {
            tab.path
                .as_deref()
                .filter(|path| taken.iter().any(|t| t == path))
        })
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

    /// 批注引用的代码在哪个文件里，写成给人看的样子。
    pub fn place_label(&self, place: &Place) -> String {
        if let Some(commit) = &place.commit {
            return commit.file.clone();
        }
        // 看历史提交时，原来工作区里的文件也省去它的根目录。
        let viewing = self.viewing.as_ref();
        let inside = viewing.and_then(|viewing| place.path.strip_prefix(&viewing.workspace).ok());
        match inside {
            Some(inside) => inside.to_string_lossy().into_owned(),
            None => self.relative_label(&place.path),
        }
    }

    /// `path` 是正在看的那次提交里的文件时，说明是哪次提交。
    pub(super) fn cited_commit(&self, path: &Path) -> Option<CitedCommit> {
        let viewing = self.viewing.as_ref()?;
        path.starts_with(&self.workspace_root).then(|| CitedCommit {
            hash: viewing.commit.hash.clone(),
            short: viewing.commit.short.clone(),
            file: self.relative_label(path),
        })
    }

    /// `path` 归哪个语言服务器管。
    pub fn lsp_client_key(&self, path: &Path) -> Option<LspClientKey> {
        self.lsp.roots.client_key(&self.workspace_root, path)
    }

    /// 等着服务器回答的问题；用户已经去做别的事了就没有。
    pub fn awaited_question(&self) -> Option<&WaitingQuestion> {
        let question = self.lsp.waiting.as_ref()?;
        let tab = question.request.tab(&self.editor)?;
        let is_in_front = match question.command {
            Command::LspReferences => self.ui.overlay.active == Some(OverlayKind::Locations),
            _ => self.ui.focus == FocusTarget::Editor && !self.ui.overlay.is_visible(),
        };
        let is_same_place =
            tab.edit_version == question.request.version && tab.buffer.cursor() == question.cursor;
        (is_in_front && is_same_place).then_some(question)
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
            OverlayKind::Notes => &self.notes.list,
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
            OverlayKind::Notes => &mut self.notes.list,
        }
    }
}

#[derive(Debug, Default)]
pub struct LspState {
    roots: ProjectRoots,
    pub server_capabilities: FxHashMap<LspClientKey, LspServerCapabilities>,
    pub server_status: FxHashMap<LspClientKey, LspServerStatus>,
    pub(in crate::kernel) waiting: Option<WaitingQuestion>,
}

/// 服务器加载完之前问的跳转或引用，等它能答了再替用户问一遍。
#[derive(Debug, Clone)]
pub struct WaitingQuestion {
    pub command: Command,
    pub(in crate::kernel) server: LspClientKey,
    pub(in crate::kernel) request: PopupRequest,
    pub(in crate::kernel) cursor: (usize, usize),
    /// 问过了，没答上来，要再问。
    pub(in crate::kernel) is_unanswered: bool,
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

    /// 剪切的文件被移走了就不再粘贴；复制的跟着改名。
    pub fn rename_in_clipboard(&mut self, from: &Path, to: &Path) -> bool {
        let clipboard = self.clipboard.as_mut();
        let renamed = clipboard.and_then(|it| Some((renamed_path(&it.path, from, to)?, it)));
        let Some((path, payload)) = renamed else {
            return false;
        };
        match payload.mode {
            ExplorerClipboardMode::Cut => self.clipboard = None,
            ExplorerClipboardMode::Copy => payload.path = path,
        }
        true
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
        self.mark_stale(parent_id);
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

    /// 这个目录正在读：结果送到时已经旧了，还要再读一次。
    fn mark_stale(&mut self, dir: NodeId) {
        if self.tree.load_state(dir) == Some(LoadState::Loading) {
            self.tree.set_load_state(dir, LoadState::LoadingStale);
        }
    }

    fn mark_parent_stale(&mut self, path: &Path) {
        let parent = path.parent();
        if let Some(id) = parent.and_then(|dir| self.tree.find_node_by_path(dir)) {
            self.mark_stale(id);
        }
    }

    pub fn apply_path_deleted(&mut self, path: PathBuf) -> bool {
        self.mark_parent_stale(&path);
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

        self.mark_parent_stale(&from);
        self.mark_parent_stale(&to);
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

    pub fn apply_dir_loaded(
        &mut self,
        path: PathBuf,
        entries: Vec<DirEntryInfo>,
    ) -> (bool, Vec<Effect>) {
        let Some(node_id) = self.tree.find_node_by_path(&path) else {
            return (false, Vec::new());
        };
        let is_stale = self.tree.load_state(node_id) == Some(LoadState::LoadingStale);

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
        if is_stale {
            return self.request_dir_reload(path);
        }
        self.refresh_rows();
        (true, Vec::new())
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

        // 根目录不能收起再展开，上次没读出来的在这里重读。
        let is_unread_root = node_id == self.tree.root()
            && self.tree.load_state(node_id) == Some(LoadState::NotLoaded);
        if is_unread_root || self.tree.load_state(node_id) == Some(LoadState::Loaded) {
            self.tree.set_load_state(node_id, LoadState::Loading);
            self.refresh_rows();
            return (true, vec![Effect::LoadDir(path)]);
        }
        self.mark_stale(node_id);
        (false, Vec::new())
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
            Some(LoadState::Loading | LoadState::LoadingStale) => (false, Vec::new()),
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
