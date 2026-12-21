use std::path::PathBuf;
use std::time::Instant;

use crate::core::Command;
use crate::kernel::editor::EditorAction;
use crate::kernel::lsp_status::{LspProgressUpdate, LspServerPhase};
use crate::kernel::panel::locations::LocationItem;
use crate::kernel::panel::problems::ProblemItem;
use crate::kernel::panel::symbols::SymbolItem;
use crate::kernel::services::ports::DirEntryInfo;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::services::ports::GlobalSearchMessage;
use crate::kernel::services::ports::LspCodeAction;
use crate::kernel::services::ports::LspCommand;
use crate::kernel::services::ports::LspCompletionItem;
use crate::kernel::services::ports::LspFoldingRange;
use crate::kernel::services::ports::LspInlayHint;
use crate::kernel::services::ports::LspServerCapabilities;
use crate::kernel::services::ports::LspServerKind;
use crate::kernel::services::ports::LspSignatureHelpPayload;
use crate::kernel::services::ports::LspTextEdit;
use crate::kernel::services::ports::LspWorkspaceEdit;
use crate::kernel::services::ports::{LspHoverPayload, LspHoverPreviewPayload};

#[derive(Debug, Clone)]
pub enum Action {
    RunCommand(Command),
    Editor(EditorAction),
    OpenPath(PathBuf),
    Tick,
    SetOutlineVisible(bool),
    EditorConfigUpdated {
        config: EditorConfig,
    },
    InputDialogAppend(char),
    InputDialogBackspace,
    InputDialogCursorLeft,
    InputDialogCursorRight,
    InputDialogAccept,
    InputDialogCancel,
    CommandLineAppend(char),
    EditorSetActivePane {
        pane: usize,
    },
    SidebarSetWidth {
        width: u16,
    },
    ExplorerSetViewHeight {
        height: usize,
    },
    ExplorerMoveSelection {
        delta: isize,
    },
    ExplorerScroll {
        delta: isize,
    },
    ExplorerActivate,
    ExplorerCollapse,
    ExplorerClickRow {
        row: usize,
        now: Instant,
    },
    ContextMenuOpen {
        request: crate::kernel::state::ContextMenuRequest,
        x: u16,
        y: u16,
    },
    ContextMenuClose,
    ContextMenuMoveSelection {
        delta: isize,
    },
    ContextMenuSetSelected {
        index: usize,
    },
    ContextMenuConfirm,
    ExplorerMovePath {
        from: PathBuf,
        to: PathBuf,
    },
    SearchSetViewHeight {
        height: usize,
    },
    SearchAppend(char),
    SearchBackspace,
    SearchClickRow {
        row: usize,
    },
    SearchStarted {
        search_id: u64,
    },
    SearchMessage(GlobalSearchMessage),
    ProblemsClickRow {
        row: usize,
    },
    ProblemsSetViewHeight {
        height: usize,
    },
    CodeActionsClickRow {
        row: usize,
    },
    CodeActionsSetViewHeight {
        height: usize,
    },
    LocationsClickRow {
        row: usize,
    },
    LocationsSetViewHeight {
        height: usize,
    },
    SymbolsClickRow {
        row: usize,
    },
    SymbolsSetViewHeight {
        height: usize,
    },
    LspDiagnostics {
        path: PathBuf,
        items: Vec<ProblemItem>,
    },
    /// 在悬浮窗里显示某个位置（当前标签页的字符偏移）上的诊断。
    HoverProblemsAt {
        char_offset: usize,
    },
    LspHoverClear,
    LspHoverResponse {
        session: i32,
        payload: LspHoverPayload,
    },
    LspHoverImplementationPreview {
        session: i32,
        payload: LspHoverPreviewPayload,
    },
    LspHoverDefinitionPreview {
        session: i32,
        payload: LspHoverPreviewPayload,
    },
    LspDefinition {
        path: PathBuf,
        line: u32,
        column: u32,
    },
    LspReferences {
        items: Vec<LocationItem>,
    },
    LspCodeActions {
        items: Vec<LspCodeAction>,
    },
    LspSymbols {
        items: Vec<SymbolItem>,
    },
    LspServerCapabilities {
        server: LspServerKind,
        root: PathBuf,
        capabilities: LspServerCapabilities,
    },
    LspInlayHints {
        path: PathBuf,
        version: u64,
        range: crate::kernel::services::ports::LspRange,
        hints: Vec<LspInlayHint>,
    },
    LspFoldingRanges {
        path: PathBuf,
        version: u64,
        ranges: Vec<LspFoldingRange>,
    },
    LspCompletion {
        items: Vec<LspCompletionItem>,
        is_incomplete: bool,
    },
    LspCompletionResolved {
        id: u64,
        detail: Option<String>,
        documentation: Option<String>,
        insert_text: Option<String>,
        insert_text_format: Option<crate::kernel::services::ports::LspInsertTextFormat>,
        insert_range: Option<crate::kernel::services::ports::LspRange>,
        replace_range: Option<crate::kernel::services::ports::LspRange>,
        additional_text_edits: Vec<LspTextEdit>,
        command: Option<LspCommand>,
    },
    LspSignatureHelp {
        payload: LspSignatureHelpPayload,
    },
    LspApplyWorkspaceEdit {
        edit: LspWorkspaceEdit,
    },
    LspServerPhase {
        server: LspServerKind,
        root: PathBuf,
        phase: LspServerPhase,
    },
    LspProgress {
        server: LspServerKind,
        root: PathBuf,
        token: String,
        update: LspProgressUpdate,
    },
    CompletionClose,
    CompletionMoveSelection {
        delta: isize,
    },
    CompletionConfirm,
    DirLoaded {
        path: PathBuf,
        entries: Vec<DirEntryInfo>,
    },
    DirLoadError {
        path: PathBuf,
    },
    SetHoveredTab {
        pane: usize,
        index: usize,
    },
    ClearHoveredTab,
    ShowConfirmDialog {
        message: String,
        on_confirm: crate::kernel::state::PendingAction,
    },
    ConfirmDialogAccept,
    ConfirmDialogCancel,
    ExplorerPathCreated {
        path: PathBuf,
        is_dir: bool,
    },
    ExplorerPathDeleted {
        path: PathBuf,
    },
    ExplorerPathRenamed {
        from: PathBuf,
        to: PathBuf,
    },
    ExplorerDirChanged {
        path: PathBuf,
    },
}
