use std::path::PathBuf;
use std::time::Instant;

use crate::core::Command;
use crate::kernel::editor::{EditorAction, TabId};
use crate::kernel::lsp_status::{LspProgressUpdate, LspServerPhase};
use crate::kernel::notes::NoteAction;
use crate::kernel::panel::locations::LocationItem;
use crate::kernel::panel::problems::ProblemItem;
use crate::kernel::panel::symbols::SymbolItem;
use crate::kernel::services::ports::DirEntryInfo;
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::services::ports::GlobalSearchMessage;
use crate::kernel::services::ports::LspCodeAction;
use crate::kernel::services::ports::LspCompletionItem;
use crate::kernel::services::ports::LspFoldingRange;
use crate::kernel::services::ports::LspInlayHint;
use crate::kernel::services::ports::LspServerCapabilities;
use crate::kernel::services::ports::LspServerKind;
use crate::kernel::services::ports::LspSignatureHelpPayload;
use crate::kernel::services::ports::LspWorkspaceEdit;
use crate::kernel::services::ports::{LspHoverBlock, LspResolvedCompletion};
use crate::kernel::state::OverlayKind;
use crate::kernel::state::{ConfirmDialog, HoverSection};
use crate::kernel::symbol_card::{SymbolCard, SymbolQuestions, TypeNote, Usages};

#[derive(Debug, Clone)]
pub enum Action {
    RunCommand(Command),
    Editor(EditorAction),
    OpenPath(PathBuf),
    /// 把标签页原样存盘，末尾不补换行。
    SaveAsIs(TabId),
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
    /// 命令行正在写的那个文件夹里有这些东西。
    FolderListed {
        typed: String,
        entries: Vec<DirEntryInfo>,
    },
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
    /// 「快速打开」里排在最前的文件。
    RecentFiles(Vec<String>),
    /// 工作区里的文件列好了。
    FilesListed(Vec<String>),
    /// 跳到当前文件的某一行，从 0 数起。
    JumpToLine(usize),
    /// 打开文件并跳到某一行，从 0 数起。
    OpenAt {
        path: PathBuf,
        line: usize,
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
    LspHover {
        session: i32,
        section: HoverSection,
        blocks: Vec<LspHoverBlock>,
    },
    /// 悬停的是什么符号，以及接着要问的。`path` 是问的时候所在的文件。
    LspHoverCard {
        session: i32,
        path: PathBuf,
        card: SymbolCard,
        questions: SymbolQuestions,
    },
    /// 声明里提到的第 `order` 种类型是什么意思。
    LspHoverTypes {
        session: i32,
        order: usize,
        notes: Vec<TypeNote>,
    },
    LspHoverUsages {
        session: i32,
        usages: Usages,
    },
    /// 在悬浮窗里点了一个类型或函数的名字，已经去问了。
    LspHoverFollow {
        name: String,
    },
    /// 退回到点过来的第 `depth` 层。
    LspHoverBack {
        depth: usize,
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
    /// 其中一个服务器在整个工作区里找到的，接在别的服务器找到的后面。
    LspWorkspaceSymbols {
        items: Vec<SymbolItem>,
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
        resolved: Box<LspResolvedCompletion>,
    },
    LspSignatureHelp {
        payload: LspSignatureHelpPayload,
    },
    /// 服务器还没答完，文件又改了，这次不会有答案；`command` 是当初问的。
    LspAnswerOutdated {
        command: Command,
    },
    /// 服务器还在加载，没答上来；`command` 是当初问的。
    LspNotReadyToAnswer {
        command: Command,
    },
    LspApplyWorkspaceEdit {
        edit: LspWorkspaceEdit,
    },
    LspServerPhase {
        /// 实际启动的是哪个程序。
        name: &'static str,
        server: LspServerKind,
        root: PathBuf,
        phase: LspServerPhase,
    },
    /// 工程开始加载，或者加载完了。
    LspLoading {
        server: LspServerKind,
        root: PathBuf,
        is_loading: bool,
    },
    LspProgress {
        server: LspServerKind,
        root: PathBuf,
        token: String,
        update: LspProgressUpdate,
    },
    Note(NoteAction),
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
    /// 关掉标签页；有没保存的修改时先问。
    CloseTab {
        index: usize,
    },
    ShowConfirmDialog(ConfirmDialog),
    /// 选了确认框里的第几项。
    ConfirmDialogChoose(usize),
    ConfirmDialogCancel,
    /// 写之前发现别的程序改过这个文件，没有写进去。
    SaveRefused(PathBuf),
    ShowNotice(String),
    /// 说一声做了什么，不是出错。
    ShowInfo(String),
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
