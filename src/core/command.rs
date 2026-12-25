//! 命令系统：语义命令定义
//!
//! `Command` 是与具体按键解耦的语义命令枚举。`from_name` 不认识的名字成为
//! `Command::Custom`，执行时在状态栏说明没有这个命令。

use super::edit::{Edit, Motion, Operator, Target};
use super::vim::VimCommand;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Command {
    Escape,

    // ==================== 光标移动 ====================
    /// 走几步。
    Move(Motion, usize),
    /// 走几步，同时选中经过的内容。
    Select(Motion, usize),

    // ==================== 编辑操作 ====================
    Edit(Edit),
    InsertChar(char),
    InsertNewline,
    InsertTab,
    /// 在代码片段里跳到上一个占位符，否则去掉一级缩进。
    Outdent,
    MoveLineUp,
    MoveLineDown,
    DuplicateLineUp,
    DuplicateLineDown,
    Vim(VimCommand),

    // ==================== 选择操作 ====================
    ClearSelection,
    SelectAll,
    SelectWord,
    SelectLine,

    // ==================== Multi-Cursor ====================
    AddCursorAbove,
    AddCursorBelow,
    AddCursorAtNextMatch,
    AddCursorAtAllMatches,
    RemoveSecondaryCursors,

    // ==================== 滚动操作 ====================
    ScrollUp,
    ScrollDown,

    // ==================== 文件操作 ====================
    Save,
    SaveAndQuit,
    /// 不要正在编辑的文件里没保存的修改；别的文件没保存照样会问。
    QuitWithoutSaving,
    OpenFile,
    CloseTab,
    NextTab,
    PrevTab,
    ReloadFromDisk,

    // ==================== 跳转 ====================
    JumpBack,
    JumpForward,
    /// 从 1 数起。
    GoToLine {
        line: usize,
        column: Option<usize>,
    },

    // ==================== Explorer（侧边栏） ====================
    ExplorerUp,
    ExplorerDown,
    ExplorerActivate,
    ExplorerCollapse,
    ExplorerScrollUp,
    ExplorerScrollDown,
    ExplorerNewFile,
    ExplorerNewFolder,
    ExplorerRename,
    ExplorerDelete,
    ExplorerCut,
    ExplorerCopy,
    ExplorerPaste,

    // ==================== 系统操作 ====================
    Quit,
    Undo,
    Redo,
    Copy,
    CopyWithLocation,
    Cut,
    Paste,

    // ==================== 查找替换 ====================
    Find,
    FindNext,
    FindPrev,
    Replace,

    // ==================== Editor Search Bar ====================
    EditorSearchBarClose,
    EditorSearchBarSwitchField,
    EditorSearchBarToggleCaseSensitive,
    EditorSearchBarToggleRegex,
    EditorSearchBarToggleReplaceMode,
    EditorSearchBarCursorLeft,
    EditorSearchBarCursorRight,
    EditorSearchBarCursorHome,
    EditorSearchBarCursorEnd,
    EditorSearchBarBackspace,
    EditorSearchBarDeleteForward,
    EditorSearchBarReplaceCurrent,
    EditorSearchBarReplaceAll,

    // ==================== Search Results（居中浮层） ====================
    SearchResultsMoveUp,
    SearchResultsMoveDown,
    SearchResultsScrollUp,
    SearchResultsScrollDown,
    SearchResultsToggleExpand,
    SearchResultsOpenSelected,
    OverlayBackspace,

    // ==================== LSP ====================
    LspHover,
    LspDefinition,
    LspCompletion,
    LspSignatureHelp,
    LspFormat,
    LspFormatSelection,
    LspRename,
    LspReferences,
    LspCodeAction,
    LspDocumentSymbols,
    LspWorkspaceSymbols,
    LspInlayHints,
    LspFoldingRange,

    // ==================== Folding ====================
    EditorFoldToggle,
    EditorFold,
    EditorUnfold,

    // ==================== `:` 命令行 ====================
    OpenCommandLine,
    CommandLineClose,
    CommandLineMoveUp,
    CommandLineMoveDown,
    /// 补全，或者换到下一条候选。
    CommandLineComplete,
    CommandLineCompletePrevious,
    CommandLineCursorLeft,
    CommandLineCursorRight,
    CommandLineCursorHome,
    CommandLineCursorEnd,
    CommandLineBackspace,
    CommandLineDeleteForward,
    CommandLineDeleteToStart,
    CommandLineConfirm,

    // ==================== 视图操作 ====================
    ToggleSidebar,
    ToggleOutline,
    ToggleMinimap,
    FocusExplorer,
    FocusSearch,
    FocusEditor,
    OpenDiagnostics,
    NextProblem,
    PrevProblem,

    // ==================== 和上次提交相比的改动 ====================
    NextChange,
    PrevChange,
    /// 摊开或收起光标处改动之前的内容。
    ToggleChange,
    CloseChanges,
    RevertChange,
    /// 审阅所有没提交的改动。
    ReviewChanges,
    /// 把选中的代码放进批注。
    AddNote,
    ShowNotes,
    /// 汇总复制全部批注。
    CopyNotes,

    CloseOverlay,
    ReloadSettings,
    OpenSettings,
    HardReload,

    // 未知 `:command` 的兜底 sink（见模块文档）。
    Custom(String),
}

impl Command {
    /// 会改动正文，或者改动磁盘上的文件。看历史提交时不能用。
    pub fn changes_files(&self) -> bool {
        match self {
            Command::Edit(edit) => edit.operator != Operator::Yank,
            Command::Vim(command) => command.changes_text(),
            _ => matches!(
                self,
                Command::InsertChar(_)
                    | Command::InsertNewline
                    | Command::InsertTab
                    | Command::Outdent
                    | Command::MoveLineUp
                    | Command::MoveLineDown
                    | Command::DuplicateLineUp
                    | Command::DuplicateLineDown
                    | Command::Undo
                    | Command::Redo
                    | Command::Cut
                    | Command::Paste
                    | Command::Save
                    | Command::EditorSearchBarReplaceCurrent
                    | Command::EditorSearchBarReplaceAll
                    | Command::RevertChange
                    | Command::ExplorerNewFile
                    | Command::ExplorerNewFolder
                    | Command::ExplorerRename
                    | Command::ExplorerDelete
                    | Command::ExplorerCut
                    | Command::ExplorerPaste
                    | Command::LspCompletion
                    | Command::LspFormat
                    | Command::LspFormatSelection
                    | Command::LspRename
                    | Command::LspCodeAction
            ),
        }
    }
}

/// 常规按键用的固定组合。
impl Command {
    pub const DELETE_BACKWARD: Self = Self::Edit(Edit::new(Operator::Delete, Target::Backspace));
    pub const DELETE_FORWARD: Self =
        Self::Edit(Edit::new(Operator::Delete, Target::Motion(Motion::Right)));
    pub const DELETE_SELECTION: Self = Self::Edit(Edit::new(Operator::Delete, Target::Selection));
    pub const DELETE_TO_LINE_END: Self =
        Self::Edit(Edit::new(Operator::Delete, Target::RestOfLine));
    pub const DELETE_LINE: Self = Self::Edit(Edit::new(Operator::Delete, Target::Line));
    pub const TOGGLE_COMMENT: Self = Self::Edit(Edit::new(Operator::Comment, Target::SelectedRows));
}

impl Command {
    pub fn from_name(name: &str) -> Self {
        match name {
            "escape" => Command::Escape,
            "cursorLeft" => Command::Move(Motion::Left, 1),
            "cursorRight" => Command::Move(Motion::Right, 1),
            "cursorUp" => Command::Move(Motion::Up, 1),
            "cursorDown" => Command::Move(Motion::Down, 1),
            "cursorLineStart" => Command::Move(Motion::LineStart, 1),
            "cursorLineEnd" => Command::Move(Motion::LineEnd, 1),
            "cursorFileStart" => Command::Move(Motion::FileStart, 1),
            "cursorFileEnd" => Command::Move(Motion::FileEnd, 1),
            "cursorWordLeft" => Command::Move(Motion::WordLeft, 1),
            "cursorWordRight" => Command::Move(Motion::WordRight, 1),
            "insertNewline" => Command::InsertNewline,
            "insertTab" => Command::InsertTab,
            "outdent" => Command::Outdent,
            "toggleComment" => Command::TOGGLE_COMMENT,
            "moveLineUp" => Command::MoveLineUp,
            "moveLineDown" => Command::MoveLineDown,
            "duplicateLineUp" => Command::DuplicateLineUp,
            "duplicateLineDown" => Command::DuplicateLineDown,
            "deleteBackward" => Command::DELETE_BACKWARD,
            "deleteForward" => Command::DELETE_FORWARD,
            "deleteLine" => Command::DELETE_LINE,
            "deleteToLineEnd" => Command::DELETE_TO_LINE_END,
            "deleteSelection" => Command::DELETE_SELECTION,
            "clearSelection" => Command::ClearSelection,
            "selectAll" => Command::SelectAll,
            "selectWord" => Command::SelectWord,
            "selectLine" => Command::SelectLine,
            "extendSelectionLeft" => Command::Select(Motion::Left, 1),
            "extendSelectionRight" => Command::Select(Motion::Right, 1),
            "extendSelectionUp" => Command::Select(Motion::Up, 1),
            "extendSelectionDown" => Command::Select(Motion::Down, 1),
            "extendSelectionLineStart" => Command::Select(Motion::LineStart, 1),
            "extendSelectionLineEnd" => Command::Select(Motion::LineEnd, 1),
            "extendSelectionWordLeft" => Command::Select(Motion::WordLeft, 1),
            "extendSelectionWordRight" => Command::Select(Motion::WordRight, 1),
            "addCursorAbove" => Command::AddCursorAbove,
            "addCursorBelow" => Command::AddCursorBelow,
            "addCursorAtNextMatch" => Command::AddCursorAtNextMatch,
            "addCursorAtAllMatches" => Command::AddCursorAtAllMatches,
            "removeSecondaryCursors" => Command::RemoveSecondaryCursors,
            "scrollUp" => Command::ScrollUp,
            "scrollDown" => Command::ScrollDown,
            "pageUp" => Command::Move(Motion::PageUp, 1),
            "pageDown" => Command::Move(Motion::PageDown, 1),
            "halfPageUp" => Command::Move(Motion::HalfPageUp, 1),
            "halfPageDown" => Command::Move(Motion::HalfPageDown, 1),
            "save" => Command::Save,
            "saveAndQuit" => Command::SaveAndQuit,
            "quitWithoutSaving" => Command::QuitWithoutSaving,
            "openFile" => Command::OpenFile,
            "closeTab" => Command::CloseTab,
            "nextTab" => Command::NextTab,
            "prevTab" => Command::PrevTab,
            "reloadFromDisk" => Command::ReloadFromDisk,
            "jumpBack" => Command::JumpBack,
            "jumpForward" => Command::JumpForward,
            "explorerUp" => Command::ExplorerUp,
            "explorerDown" => Command::ExplorerDown,
            "explorerActivate" => Command::ExplorerActivate,
            "explorerCollapse" => Command::ExplorerCollapse,
            "explorerScrollUp" => Command::ExplorerScrollUp,
            "explorerScrollDown" => Command::ExplorerScrollDown,
            "explorerNewFile" => Command::ExplorerNewFile,
            "explorerNewFolder" => Command::ExplorerNewFolder,
            "explorerRename" => Command::ExplorerRename,
            "explorerDelete" => Command::ExplorerDelete,
            "explorerCut" => Command::ExplorerCut,
            "explorerCopy" => Command::ExplorerCopy,
            "explorerPaste" => Command::ExplorerPaste,
            "quit" => Command::Quit,
            "undo" => Command::Undo,
            "redo" => Command::Redo,
            "copy" => Command::Copy,
            "copyWithLocation" => Command::CopyWithLocation,
            "cut" => Command::Cut,
            "paste" => Command::Paste,
            "find" => Command::Find,
            "findNext" => Command::FindNext,
            "findPrev" => Command::FindPrev,
            "replace" => Command::Replace,
            "editorSearchBarClose" => Command::EditorSearchBarClose,
            "editorSearchBarSwitchField" => Command::EditorSearchBarSwitchField,
            "editorSearchBarToggleCaseSensitive" => Command::EditorSearchBarToggleCaseSensitive,
            "editorSearchBarToggleRegex" => Command::EditorSearchBarToggleRegex,
            "editorSearchBarToggleReplaceMode" => Command::EditorSearchBarToggleReplaceMode,
            "editorSearchBarCursorLeft" => Command::EditorSearchBarCursorLeft,
            "editorSearchBarCursorRight" => Command::EditorSearchBarCursorRight,
            "editorSearchBarCursorHome" => Command::EditorSearchBarCursorHome,
            "editorSearchBarCursorEnd" => Command::EditorSearchBarCursorEnd,
            "editorSearchBarBackspace" => Command::EditorSearchBarBackspace,
            "editorSearchBarDeleteForward" => Command::EditorSearchBarDeleteForward,
            "editorSearchBarReplaceCurrent" => Command::EditorSearchBarReplaceCurrent,
            "editorSearchBarReplaceAll" => Command::EditorSearchBarReplaceAll,
            "searchResultsMoveUp" => Command::SearchResultsMoveUp,
            "searchResultsMoveDown" => Command::SearchResultsMoveDown,
            "searchResultsScrollUp" => Command::SearchResultsScrollUp,
            "searchResultsScrollDown" => Command::SearchResultsScrollDown,
            "searchResultsToggleExpand" => Command::SearchResultsToggleExpand,
            "searchResultsOpenSelected" => Command::SearchResultsOpenSelected,
            "overlayBackspace" => Command::OverlayBackspace,
            "lspHover" => Command::LspHover,
            "lspDefinition" => Command::LspDefinition,
            "lspCompletion" => Command::LspCompletion,
            "lspSignatureHelp" => Command::LspSignatureHelp,
            "lspFormat" => Command::LspFormat,
            "lspFormatSelection" => Command::LspFormatSelection,
            "lspRename" => Command::LspRename,
            "lspReferences" => Command::LspReferences,
            "lspCodeAction" => Command::LspCodeAction,
            "lspDocumentSymbols" => Command::LspDocumentSymbols,
            "lspWorkspaceSymbols" => Command::LspWorkspaceSymbols,
            "lspInlayHints" => Command::LspInlayHints,
            "lspFoldingRange" => Command::LspFoldingRange,
            "editorFoldToggle" => Command::EditorFoldToggle,
            "editorFold" => Command::EditorFold,
            "editorUnfold" => Command::EditorUnfold,
            "openCommandLine" => Command::OpenCommandLine,
            "commandLineClose" => Command::CommandLineClose,
            "commandLineMoveUp" => Command::CommandLineMoveUp,
            "commandLineMoveDown" => Command::CommandLineMoveDown,
            "commandLineComplete" => Command::CommandLineComplete,
            "commandLineCompletePrevious" => Command::CommandLineCompletePrevious,
            "commandLineCursorLeft" => Command::CommandLineCursorLeft,
            "commandLineCursorRight" => Command::CommandLineCursorRight,
            "commandLineCursorHome" => Command::CommandLineCursorHome,
            "commandLineCursorEnd" => Command::CommandLineCursorEnd,
            "commandLineBackspace" => Command::CommandLineBackspace,
            "commandLineDeleteForward" => Command::CommandLineDeleteForward,
            "commandLineDeleteToStart" => Command::CommandLineDeleteToStart,
            "commandLineConfirm" => Command::CommandLineConfirm,
            "toggleSidebar" => Command::ToggleSidebar,
            "toggleOutline" => Command::ToggleOutline,
            "toggleMinimap" => Command::ToggleMinimap,
            "focusExplorer" => Command::FocusExplorer,
            "focusSearch" => Command::FocusSearch,
            "focusEditor" => Command::FocusEditor,
            "openDiagnostics" => Command::OpenDiagnostics,
            "nextProblem" => Command::NextProblem,
            "prevProblem" => Command::PrevProblem,
            "nextChange" => Command::NextChange,
            "prevChange" => Command::PrevChange,
            "toggleChange" => Command::ToggleChange,
            "closeChanges" => Command::CloseChanges,
            "revertChange" => Command::RevertChange,
            "reviewChanges" => Command::ReviewChanges,
            "addNote" => Command::AddNote,
            "showNotes" => Command::ShowNotes,
            "copyNotes" => Command::CopyNotes,
            "closeOverlay" => Command::CloseOverlay,
            "reloadSettings" => Command::ReloadSettings,
            "openSettings" => Command::OpenSettings,
            "hardReload" => Command::HardReload,
            other => Command::Custom(other.to_string()),
        }
    }
}
