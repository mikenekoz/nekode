use std::path::PathBuf;

use crate::kernel::editor::{ParseJob, ReloadRequest, TabId};
use crate::kernel::language::IndentUnit;
use crate::kernel::services::ports::{
    LspCommand, LspCompletionItem, LspCompletionTriggerContext, LspPosition, LspPositionEncoding,
    LspRange, LspResourceOp, LspWorkspaceFileEdit,
};
use crate::models::{Matcher, Revision};
use ropey::Rope;

#[derive(Debug, Clone)]
pub enum Effect {
    LoadFile(PathBuf),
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
    },
    SetClipboardText(String),
    RequestClipboardText {
        pane: usize,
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
