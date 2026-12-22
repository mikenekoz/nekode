use std::path::PathBuf;

use crate::core::vim::VimCommand;
use crate::kernel::editor::{ParseJob, ReloadRequest, TabId};
use crate::kernel::language::IndentUnit;
use crate::kernel::services::ports::{
    LspClientKey, LspCommand, LspCompletionItem, LspCompletionTriggerContext, LspPosition,
    LspPositionEncoding, LspRange, LspResourceOp, LspWorkspaceFileEdit,
};
use crate::models::{Matcher, Revision};
use ropey::Rope;

#[derive(Debug, Clone)]
pub enum Effect {
    LoadFile(PathBuf),
    /// 打开文件，还没有这个文件就从空的开始写，存盘时才建。
    EditFile(PathBuf),
    /// 把正文另存一份，标签页还是原来那个文件。
    SaveCopy {
        path: PathBuf,
        rope: Rope,
        overwrite: bool,
    },
    /// 看看文件夹里有什么，给命令行补全路径。`typed` 是输入里写的样子。
    ListFolder {
        typed: String,
        path: PathBuf,
    },
    LoadDir(PathBuf),
    CreateFile(PathBuf),
    CreateDir(PathBuf),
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
    DeletePath {
        path: PathBuf,
    },
    ReloadSettings,
    OpenSettings,
    ReviewChanges,
    CloseReview,
    /// 在审阅里显示改动前的第几行，从 0 数起。
    ShowOldCode {
        path: PathBuf,
        row: usize,
    },
    /// 列出工作区里的所有文件。
    ListFiles {
        root: PathBuf,
    },
    /// 开始新的全局搜索；上一次的随之停下。
    StartGlobalSearch {
        root: PathBuf,
        matcher: Matcher,
    },
    CancelGlobalSearch,
    ParseSyntax {
        tab_id: TabId,
        job: ParseJob,
    },
    WriteFile {
        pane: usize,
        path: PathBuf,
        rope: Rope,
        /// `rope` 是哪个状态的内容，写完之后据此判断还有没有未保存的修改。
        revision: Revision,
        /// 已经答应了盖掉别的程序写的内容。
        overwrite: bool,
    },
    SetClipboardText(String),
    /// 读剪贴板。写了 `put` 就按 vim 的规矩贴上，否则当作打字。
    RequestClipboardText {
        pane: usize,
        put: Option<VimCommand>,
    },
    LspHoverRequest {
        path: PathBuf,
        position: LspPosition,
    },
    LspDefinitionRequest {
        path: PathBuf,
        position: LspPosition,
    },
    LspReferencesRequest {
        path: PathBuf,
        position: LspPosition,
    },
    LspDocumentSymbolsRequest {
        path: PathBuf,
    },
    LspWorkspaceSymbolsRequest {
        query: String,
        /// 已经知道不会找的服务器，不用问。
        unable: Vec<LspClientKey>,
    },
    LspCodeActionRequest {
        path: PathBuf,
        position: LspPosition,
    },
    LspCompletionRequest {
        path: PathBuf,
        position: LspPosition,
        trigger: LspCompletionTriggerContext,
    },
    LspCompletionResolveRequest {
        path: PathBuf,
        item: Box<LspCompletionItem>,
    },
    LspSignatureHelpRequest {
        path: PathBuf,
        position: LspPosition,
    },
    LspRenameRequest {
        path: PathBuf,
        position: LspPosition,
        new_name: String,
    },
    LspFormatRequest {
        path: PathBuf,
        indent: IndentUnit,
    },
    LspRangeFormatRequest {
        path: PathBuf,
        range: LspRange,
        indent: IndentUnit,
    },
    LspInlayHintsRequest {
        path: PathBuf,
        version: u64,
        range: LspRange,
    },
    LspFoldingRangeRequest {
        path: PathBuf,
        version: u64,
    },
    LspExecuteCommand {
        path: PathBuf,
        command: LspCommand,
    },
    LspShutdown,
    ApplyFileEdits {
        position_encoding: LspPositionEncoding,
        resource_ops: Vec<LspResourceOp>,
        edits: Vec<LspWorkspaceFileEdit>,
    },
    Restart {
        root: PathBuf,
    },
    ReloadFile(ReloadRequest),
}
