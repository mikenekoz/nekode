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
use crate::kernel::state::ConfirmDialog;
use crate::kernel::state::OverlayKind;

#[derive(Debug, Clone)]
pub enum Action {
    RunCommand(Command),
    Editor(EditorAction),
    OpenPath(PathBuf),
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
    /// 点了命令行的第几条候选。
    CommandLineChoose(usize),
    SidebarSetWidth {
        width: u16,
    },
    ExplorerSetViewHeight {
        height: usize,
    },
    ExplorerScroll {
        delta: isize,
    },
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
    /// 点了某个浮层列表的一行。
    ListClickRow {
        kind: OverlayKind,
        row: usize,
    },
    ListSetViewHeight {
        kind: OverlayKind,
        height: usize,
    },
    /// 往浮层的输入框里输入文字。
    OverlayInput(String),
    /// 工作区里的文件列好了，最近打开的在前。
    FilesListed(Vec<String>),
    /// 跳到当前文件的某一行，从 0 数起。
    JumpToLine(usize),
    SearchStarted {
        search_id: u64,
    },
    SearchMessage(GlobalSearchMessage),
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
    /// 关掉标签页；有没保存的修改时先问。
    CloseTab {
        pane: usize,
        index: usize,
    },
    ShowConfirmDialog(ConfirmDialog),
    /// 选了确认框里的第几项。
    ConfirmDialogChoose(usize),
    ConfirmDialogCancel,
    ShowNotice(String),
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
