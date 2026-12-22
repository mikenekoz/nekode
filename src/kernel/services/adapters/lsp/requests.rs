//! 发给语言服务器的请求。同类请求只认最后一个，前面还没答复的会撤掉。

use super::convert::{completion_item_to_lsp, path_to_url, position_to_lsp, range_to_lsp};
use super::{lock, DocVersions, LspClient};
use crate::kernel::language::IndentUnit;
use crate::kernel::services::ports::{
    LspCommand, LspCompletionItem, LspCompletionTriggerContext, LspCompletionTriggerKind,
    LspPosition, LspRange,
};
use lsp_server::{Message, Request, RequestId};
use lsp_types::notification::Cancel;
use lsp_types::request;
use lsp_types::{TextDocumentIdentifier, TextDocumentPositionParams};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// 请求的种类，连同处理答复时要用的信息。
#[derive(Debug, Clone)]
pub(super) enum LspRequestKind {
    Hover {
        session: i32,
    },
    HoverImplementation {
        session: i32,
        max_lines: usize,
    },
    HoverDefinition {
        session: i32,
        max_lines: usize,
    },
    Definition,
    References,
    DocumentSymbols {
        path: PathBuf,
    },
    WorkspaceSymbols,
    CodeAction {
        versions: DocVersions,
    },
    Completion,
    CompletionResolve {
        item_id: u64,
    },
    InlayHints {
        path: PathBuf,
        version: u64,
        range: LspRange,
    },
    FoldingRange {
        path: PathBuf,
        version: u64,
    },
    SignatureHelp,
    /// `versions` 是问的时候各个文件的版本，答复里的位置照着它们算。
    Rename {
        versions: DocVersions,
    },
    Format {
        path: PathBuf,
        version: Option<u64>,
    },
    ExecuteCommand,
    Shutdown,
}

impl LspRequestKind {
    /// 用户按了键在等结果，出错要让他知道；其余的是编辑器自己顺带问的。
    pub(super) fn is_asked_by_user(&self) -> bool {
        matches!(
            self,
            Self::Definition
                | Self::References
                | Self::DocumentSymbols { .. }
                | Self::WorkspaceSymbols
                | Self::CodeAction { .. }
                | Self::Rename { .. }
                | Self::Format { .. }
                | Self::ExecuteCommand
        )
    }

    fn replaces(&self, older: &Self) -> bool {
        // 命令有副作用，每一条都要执行完。
        std::mem::discriminant(self) == std::mem::discriminant(older)
            && !matches!(self, Self::ExecuteCommand)
    }

    fn is_hover(&self) -> bool {
        matches!(
            self,
            Self::Hover { .. } | Self::HoverImplementation { .. } | Self::HoverDefinition { .. }
        )
    }
}

/// 已经发出、还在等答复的请求。
#[derive(Default)]
pub(super) struct InFlightRequests(Vec<(i32, LspRequestKind)>);

impl InFlightRequests {
    pub(super) fn remove(&mut self, id: &RequestId) -> Option<LspRequestKind> {
        let index = self
            .0
            .iter()
            .position(|(sent, _)| RequestId::from(*sent) == *id)?;
        Some(self.0.swap_remove(index).1)
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn insert(&mut self, id: i32, kind: LspRequestKind) {
        self.0.push((id, kind));
    }

    /// 不再等这些请求，返回它们的编号。
    fn withdraw(&mut self, unwanted: impl Fn(&LspRequestKind) -> bool) -> Vec<i32> {
        let withdrawn = self.0.extract_if(.., |(_, kind)| unwanted(kind));
        withdrawn.map(|(id, _)| id).collect()
    }
}

impl LspClient {
    fn request<R: request::Request>(&mut self, kind: LspRequestKind, params: R::Params) {
        self.cancel(|older| kind.replaces(older));
        let id = self.next_id();
        tracing::debug!(id, ?kind, "lsp request");
        lock(&self.in_flight).insert(id, kind);
        let request = Request::new(id.into(), R::METHOD.to_string(), params);
        self.send(Message::Request(request));
    }

    fn cancel(&mut self, unwanted: impl Fn(&LspRequestKind) -> bool) {
        let withdrawn = lock(&self.in_flight).withdraw(unwanted);
        for id in withdrawn {
            self.notify::<Cancel>(lsp_types::CancelParams {
                id: lsp_types::NumberOrString::Number(id),
            });
        }
    }

    /// 服务器已经知道的文档。
    fn document(&mut self, path: &Path) -> Option<TextDocumentIdentifier> {
        if !self.ensure_started() || !self.doc_versions.contains_key(path) {
            tracing::debug!(path = %path.display(), "lsp request skipped, document is not open");
            return None;
        }
        path_to_url(path).map(TextDocumentIdentifier::new)
    }

    fn document_position(
        &mut self,
        path: &Path,
        position: LspPosition,
    ) -> Option<TextDocumentPositionParams> {
        let document = self.document(path)?;
        let position = position_to_lsp(position);
        Some(TextDocumentPositionParams::new(document, position))
    }

    /// `preview_lines` 不为空时，把定义和实现的源码也取来，各自最多这么多行。
    pub fn request_hover(
        &mut self,
        path: &Path,
        position: LspPosition,
        preview_lines: Option<usize>,
    ) {
        let Some(at) = self.document_position(path, position) else {
            return;
        };
        self.cancel_hover();
        // 三个答复拼成一个弹窗，用第一个请求的编号认领。
        let session = self.next_id;
        self.request::<request::HoverRequest>(
            LspRequestKind::Hover { session },
            lsp_types::HoverParams {
                text_document_position_params: at.clone(),
                work_done_progress_params: Default::default(),
            },
        );
        if let Some(max_lines) = preview_lines {
            self.request::<request::GotoImplementation>(
                LspRequestKind::HoverImplementation { session, max_lines },
                definition_params(at.clone()),
            );
            self.request::<request::GotoDefinition>(
                LspRequestKind::HoverDefinition { session, max_lines },
                definition_params(at),
            );
        }
    }

    pub fn cancel_hover(&mut self) {
        self.cancel(LspRequestKind::is_hover);
    }

    pub fn request_definition(&mut self, path: &Path, position: LspPosition) {
        if let Some(at) = self.document_position(path, position) {
            let kind = LspRequestKind::Definition;
            self.request::<request::GotoDefinition>(kind, definition_params(at));
        }
    }

    pub fn request_references(&mut self, path: &Path, position: LspPosition) {
        let Some(at) = self.document_position(path, position) else {
            return;
        };
        self.request::<request::References>(
            LspRequestKind::References,
            lsp_types::ReferenceParams {
                text_document_position: at,
                context: lsp_types::ReferenceContext {
                    include_declaration: true,
                },
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
        );
    }

    pub fn request_document_symbols(&mut self, path: &Path) {
        let Some(text_document) = self.document(path) else {
            return;
        };
        self.request::<request::DocumentSymbolRequest>(
            LspRequestKind::DocumentSymbols { path: path.into() },
            lsp_types::DocumentSymbolParams {
                text_document,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
        );
    }

    pub fn request_workspace_symbols(&mut self, query: String) {
        if !self.ensure_started() {
            return;
        }
        self.request::<request::WorkspaceSymbolRequest>(
            LspRequestKind::WorkspaceSymbols,
            lsp_types::WorkspaceSymbolParams {
                query,
                ..Default::default()
            },
        );
    }

    pub fn request_code_action(&mut self, path: &Path, position: LspPosition) {
        let Some(text_document) = self.document(path) else {
            return;
        };
        let at = position_to_lsp(position);
        self.request::<request::CodeActionRequest>(
            LspRequestKind::CodeAction {
                versions: self.doc_versions.clone(),
            },
            lsp_types::CodeActionParams {
                text_document,
                range: lsp_types::Range::new(at, at),
                context: Default::default(),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
        );
    }

    pub fn request_completion(
        &mut self,
        path: &Path,
        position: LspPosition,
        trigger: LspCompletionTriggerContext,
    ) {
        let Some(at) = self.document_position(path, position) else {
            return;
        };
        let context = lsp_types::CompletionContext {
            trigger_kind: match trigger.kind {
                LspCompletionTriggerKind::Invoked => lsp_types::CompletionTriggerKind::INVOKED,
                LspCompletionTriggerKind::TriggerCharacter => {
                    lsp_types::CompletionTriggerKind::TRIGGER_CHARACTER
                }
            },
            trigger_character: trigger.character.map(String::from),
        };
        self.request::<request::Completion>(
            LspRequestKind::Completion,
            lsp_types::CompletionParams {
                text_document_position: at,
                context: Some(context),
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
        );
    }

    pub fn request_completion_resolve(&mut self, item: &LspCompletionItem) {
        if !self.ensure_started() {
            return;
        }
        let kind = LspRequestKind::CompletionResolve { item_id: item.id };
        self.request::<request::ResolveCompletionItem>(kind, completion_item_to_lsp(item));
    }

    pub fn request_inlay_hints(&mut self, path: &Path, range: LspRange, version: u64) {
        let Some(text_document) = self.document(path) else {
            return;
        };
        self.request::<request::InlayHintRequest>(
            LspRequestKind::InlayHints {
                path: path.into(),
                version,
                range,
            },
            lsp_types::InlayHintParams {
                text_document,
                range: range_to_lsp(range),
                work_done_progress_params: Default::default(),
            },
        );
    }

    pub fn request_folding_range(&mut self, path: &Path, version: u64) {
        let Some(text_document) = self.document(path) else {
            return;
        };
        self.request::<request::FoldingRangeRequest>(
            LspRequestKind::FoldingRange {
                path: path.into(),
                version,
            },
            lsp_types::FoldingRangeParams {
                text_document,
                work_done_progress_params: Default::default(),
                partial_result_params: Default::default(),
            },
        );
    }

    pub fn request_signature_help(&mut self, path: &Path, position: LspPosition) {
        let Some(at) = self.document_position(path, position) else {
            return;
        };
        self.request::<request::SignatureHelpRequest>(
            LspRequestKind::SignatureHelp,
            lsp_types::SignatureHelpParams {
                context: None,
                text_document_position_params: at,
                work_done_progress_params: Default::default(),
            },
        );
    }

    pub fn request_rename(&mut self, path: &Path, position: LspPosition, new_name: String) {
        let Some(at) = self.document_position(path, position) else {
            return;
        };
        self.request::<request::Rename>(
            LspRequestKind::Rename {
                versions: self.doc_versions.clone(),
            },
            lsp_types::RenameParams {
                text_document_position: at,
                new_name,
                work_done_progress_params: Default::default(),
            },
        );
    }

    pub fn request_format(&mut self, path: &Path, indent: IndentUnit) {
        let Some(text_document) = self.document(path) else {
            return;
        };
        self.request::<request::Formatting>(
            LspRequestKind::Format {
                path: path.into(),
                version: self.doc_versions.get(path).copied(),
            },
            lsp_types::DocumentFormattingParams {
                text_document,
                options: formatting_options(indent),
                work_done_progress_params: Default::default(),
            },
        );
    }

    pub fn request_range_format(&mut self, path: &Path, range: LspRange, indent: IndentUnit) {
        let Some(text_document) = self.document(path) else {
            return;
        };
        self.request::<request::RangeFormatting>(
            LspRequestKind::Format {
                path: path.into(),
                version: self.doc_versions.get(path).copied(),
            },
            lsp_types::DocumentRangeFormattingParams {
                text_document,
                range: range_to_lsp(range),
                options: formatting_options(indent),
                work_done_progress_params: Default::default(),
            },
        );
    }

    pub fn execute_command(&mut self, command: LspCommand) {
        if !self.ensure_started() {
            return;
        }
        self.request::<request::ExecuteCommand>(
            LspRequestKind::ExecuteCommand,
            lsp_types::ExecuteCommandParams {
                command: command.command,
                arguments: command.arguments,
                work_done_progress_params: Default::default(),
            },
        );
    }

    pub fn shutdown(&mut self) {
        if self.process.is_some() && !self.exiting.swap(true, Ordering::Relaxed) {
            self.request::<request::Shutdown>(LspRequestKind::Shutdown, ());
        }
    }
}

fn definition_params(at: TextDocumentPositionParams) -> lsp_types::GotoDefinitionParams {
    lsp_types::GotoDefinitionParams {
        text_document_position_params: at,
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
    }
}

fn formatting_options(indent: IndentUnit) -> lsp_types::FormattingOptions {
    let (tab_size, insert_spaces) = match indent {
        IndentUnit::Tabs(_) => (8, false),
        IndentUnit::Spaces(width) => (width.into(), true),
    };
    lsp_types::FormattingOptions {
        tab_size,
        insert_spaces,
        ..Default::default()
    }
}
