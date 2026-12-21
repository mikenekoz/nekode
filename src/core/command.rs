//! 命令系统：语义命令定义
//!
//! `Command` 是与具体按键解耦的语义命令枚举。`Command::Custom(String)` 是未知 `:command`
//! 的兜底 sink——`from_name` 把无法识别的名字归入它，下游 reducer 记录结构化 warn 后忽略，
//! 不会静默吞掉拼错的命令。

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Command {
    Escape,

    // ==================== 光标移动 ====================
    CursorLeft,
    CursorRight,
    CursorUp,
    CursorDown,
    CursorLineStart,
    CursorLineEnd,
    CursorFileStart,
    CursorFileEnd,
    CursorWordLeft,
    CursorWordRight,

    // ==================== 编辑操作 ====================
    InsertChar(char),
    InsertNewline,
    InsertTab,
    /// 在代码片段里跳到上一个占位符，否则去掉一级缩进。
    Outdent,
    ToggleComment,
    MoveLineUp,
    MoveLineDown,
    DuplicateLineUp,
    DuplicateLineDown,
    DeleteBackward,
    DeleteForward,
    DeleteLine,
    DeleteToLineEnd,
    DeleteSelection,

    // ==================== 选择操作 ====================
    ClearSelection,
    SelectAll,
    SelectWord,
    SelectLine,
    ExtendSelectionLeft,
    ExtendSelectionRight,
    ExtendSelectionUp,
    ExtendSelectionDown,
    ExtendSelectionLineStart,
    ExtendSelectionLineEnd,
    ExtendSelectionWordLeft,
    ExtendSelectionWordRight,

    // ==================== Multi-Cursor ====================
    AddCursorAbove,
    AddCursorBelow,
    AddCursorAtNextMatch,
    AddCursorAtAllMatches,
    RemoveSecondaryCursors,

    // ==================== 滚动操作 ====================
    ScrollUp,
    ScrollDown,
    PageUp,
    PageDown,

    // ==================== 文件操作 ====================
    Save,
    SaveAndQuit,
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
    CommandLineBackspace,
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
    CloseOverlay,
    ReloadSettings,
    OpenSettings,
    HardReload,

    // 未知 `:command` 的兜底 sink（见模块文档）。
    Custom(String),
}

impl Command {
    pub fn from_name(name: &str) -> Self {
        match name {
            "escape" => Command::Escape,
            "cursorLeft" => Command::CursorLeft,
            "cursorRight" => Command::CursorRight,
            "cursorUp" => Command::CursorUp,
            "cursorDown" => Command::CursorDown,
            "cursorLineStart" => Command::CursorLineStart,
            "cursorLineEnd" => Command::CursorLineEnd,
            "cursorFileStart" => Command::CursorFileStart,
            "cursorFileEnd" => Command::CursorFileEnd,
            "cursorWordLeft" => Command::CursorWordLeft,
            "cursorWordRight" => Command::CursorWordRight,
            "insertNewline" => Command::InsertNewline,
            "insertTab" => Command::InsertTab,
            "outdent" => Command::Outdent,
            "toggleComment" => Command::ToggleComment,
            "moveLineUp" => Command::MoveLineUp,
            "moveLineDown" => Command::MoveLineDown,
            "duplicateLineUp" => Command::DuplicateLineUp,
            "duplicateLineDown" => Command::DuplicateLineDown,
            "deleteBackward" => Command::DeleteBackward,
            "deleteForward" => Command::DeleteForward,
            "deleteLine" => Command::DeleteLine,
            "deleteToLineEnd" => Command::DeleteToLineEnd,
            "deleteSelection" => Command::DeleteSelection,
            "clearSelection" => Command::ClearSelection,
            "selectAll" => Command::SelectAll,
            "selectWord" => Command::SelectWord,
            "selectLine" => Command::SelectLine,
            "extendSelectionLeft" => Command::ExtendSelectionLeft,
            "extendSelectionRight" => Command::ExtendSelectionRight,
            "extendSelectionUp" => Command::ExtendSelectionUp,
            "extendSelectionDown" => Command::ExtendSelectionDown,
            "extendSelectionLineStart" => Command::ExtendSelectionLineStart,
            "extendSelectionLineEnd" => Command::ExtendSelectionLineEnd,
            "extendSelectionWordLeft" => Command::ExtendSelectionWordLeft,
            "extendSelectionWordRight" => Command::ExtendSelectionWordRight,
            "addCursorAbove" => Command::AddCursorAbove,
            "addCursorBelow" => Command::AddCursorBelow,
            "addCursorAtNextMatch" => Command::AddCursorAtNextMatch,
            "addCursorAtAllMatches" => Command::AddCursorAtAllMatches,
            "removeSecondaryCursors" => Command::RemoveSecondaryCursors,
            "scrollUp" => Command::ScrollUp,
            "scrollDown" => Command::ScrollDown,
            "pageUp" => Command::PageUp,
            "pageDown" => Command::PageDown,
            "save" => Command::Save,
            "saveAndQuit" => Command::SaveAndQuit,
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
            "commandLineBackspace" => Command::CommandLineBackspace,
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
            "closeOverlay" => Command::CloseOverlay,
            "reloadSettings" => Command::ReloadSettings,
            "openSettings" => Command::OpenSettings,
            "hardReload" => Command::HardReload,
            other => Command::Custom(other.to_string()),
        }
    }

    pub fn is_edit_command(&self) -> bool {
        matches!(
            self,
            Command::InsertChar(_)
                | Command::InsertNewline
                | Command::InsertTab
                | Command::DeleteBackward
                | Command::DeleteForward
                | Command::DeleteLine
                | Command::DeleteToLineEnd
                | Command::DeleteSelection
                | Command::Paste
                | Command::Cut
        )
    }

    pub fn is_cursor_command(&self) -> bool {
        matches!(
            self,
            Command::CursorLeft
                | Command::CursorRight
                | Command::CursorUp
                | Command::CursorDown
                | Command::CursorLineStart
                | Command::CursorLineEnd
                | Command::CursorFileStart
                | Command::CursorFileEnd
                | Command::CursorWordLeft
                | Command::CursorWordRight
        )
    }

    pub fn is_selection_command(&self) -> bool {
        matches!(
            self,
            Command::ClearSelection
                | Command::SelectAll
                | Command::SelectWord
                | Command::SelectLine
                | Command::ExtendSelectionLeft
                | Command::ExtendSelectionRight
                | Command::ExtendSelectionUp
                | Command::ExtendSelectionDown
                | Command::ExtendSelectionLineStart
                | Command::ExtendSelectionLineEnd
                | Command::ExtendSelectionWordLeft
                | Command::ExtendSelectionWordRight
        )
    }
}

#[cfg(test)]
#[path = "../../tests/unit/core/command.rs"]
mod tests;
