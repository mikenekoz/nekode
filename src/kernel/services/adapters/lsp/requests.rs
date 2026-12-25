//! 发给语言服务器的请求。同类请求只认最后一个，前面还没答复的会撤掉。

use super::convert::{
    completion_item_to_lsp, language_id_for_path, path_to_url, position_to_lsp, range_to_lsp,
};
use super::symbol_card::{HoverOrigin, UnsavedFiles};
use super::{lock, DocVersions, LspClient};
use crate::kernel::language::IndentUnit;
use crate::kernel::services::ports::lsp::position_at_char;
use crate::kernel::services::ports::{
    LspCommand, LspCompletionItem, LspCompletionTriggerContext, LspCompletionTriggerKind,
    LspPosition, LspPositionEncoding, LspRange, LspServerKind,
};
use crate::kernel::symbol_card::SymbolQuestions;
use lsp_server::{Message, Request, RequestId};
use lsp_types::notification::{Cancel, DidCloseTextDocument, DidOpenTextDocument};
use lsp_types::request;
use lsp_types::{TextDocumentIdentifier, TextDocumentPositionParams};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 查用在哪里最多等这么久，再久就不显示了，也别让服务器白忙。
const MAX_USAGES_WAIT: Duration = Duration::from_secs(1);
/// 说明里的实现只看个开头。
const IMPLEMENTATION_LINES: usize = 10;

/// 请求的种类，连同处理答复时要用的信息。
#[derive(Debug, Clone)]
pub(super) enum LspRequestKind {
    Hover {
        session: i32,
        /// 有它就按这个服务器的习惯整理内容，没有就照原样显示。
        origin: Option<Arc<HoverOrigin>>,
    },
    HoverImplementation {
        session: i32,
        max_lines: usize,
        /// 有它就写成相对当前文件的位置。
        origin: Option<Arc<HoverOrigin>>,
        /// 定义在哪里，不能把它当成自己的实现。
        defined: Option<(PathBuf, u32)>,
    },
    HoverDefinition {
        session: i32,
        max_lines: usize,
    },
    /// 定义整理成符号的说明，见 [`HoverOrigin`]。
    HoverSymbol {
        origin: Arc<HoverOrigin>,
    },
    /// 声明里提到的第 `order` 种类型，几种一起问。
    HoverType {
        origin: Arc<HoverOrigin>,
        order: usize,
    },
    HoverUsages {
        origin: Arc<HoverOrigin>,
        /// 定义在哪里，它自己不算用到。
        defined: Option<(PathBuf, u32)>,
        /// 到这时还没有结果就算了。
        until: Instant,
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
        // 命令有副作用，每一条都要执行完；几种类型是一起问的。
        std::mem::discriminant(self) == std::mem::discriminant(older)
            && !matches!(self, Self::ExecuteCommand | Self::HoverType { .. })
    }

    fn is_hover(&self) -> bool {
        matches!(
            self,
            Self::Hover { .. }
                | Self::HoverImplementation { .. }
                | Self::HoverDefinition { .. }
                | Self::HoverSymbol { .. }
                | Self::HoverType { .. }
                | Self::HoverUsages { .. }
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

    /// `preview_lines` 不为空时，把定义和实现的源码也取来，各自最多这么多行；
    /// 会整理说明的服务器只先问定义，看了是什么再由 [`Self::request_hover_details`] 接着问。
    pub fn request_hover(
        &mut self,
        path: &Path,
        position: LspPosition,
        preview_lines: Option<usize>,
        unsaved: UnsavedFiles,
    ) {
        let Some(at) = self.document_position(path, position) else {
            return;
        };
        self.cancel_hover();
        // 三个答复拼成一个弹窗，用第一个请求的编号认领。
        let session = self.next_id;
        let explains = preview_lines.is_some() && self.server.explains_symbols();
        let origin = explains.then(|| {
            Arc::new(HoverOrigin {
                session,
                server: self.server,
                project: self.project.clone(),
                home: path.to_path_buf(),
                path: path.to_path_buf(),
                position,
                unsaved,
                files: Default::default(),
            })
        });
        self.request::<request::HoverRequest>(
            LspRequestKind::Hover {
                session,
                origin: origin.clone(),
            },
            lsp_types::HoverParams {
                text_document_position_params: at.clone(),
                work_done_progress_params: Default::default(),
            },
        );
        let Some(max_lines) = preview_lines else {
            return;
        };
        if let Some(origin) = origin {
            self.hover = Some(Arc::clone(&origin));
            let kind = LspRequestKind::HoverSymbol { origin };
            self.request::<request::GotoDefinition>(kind, definition_params(at));
        } else {
            self.request::<request::GotoImplementation>(
                LspRequestKind::HoverImplementation {
                    session,
                    max_lines,
                    origin: None,
                    defined: None,
                },
                definition_params(at.clone()),
            );
            self.request::<request::GotoDefinition>(
                LspRequestKind::HoverDefinition { session, max_lines },
                definition_params(at),
            );
        }
    }

    /// 在说明里点了一个类型或函数的名字：`path` 里第 `at` 个字符处。
    pub fn follow_hover(&mut self, path: &Path, at: usize, encoding: LspPositionEncoding) {
        let from = self.hover.clone();
        let Some((from, url)) = from.zip(path_to_url(path)) else {
            return;
        };
        let Some(file) = from.source(path) else {
            return;
        };
        self.cancel_hover();
        let position = position_at_char(file.rope(), at, encoding);
        let document = TextDocumentIdentifier::new(url);
        let at = TextDocumentPositionParams::new(document.clone(), position_to_lsp(position));
        let session = self.next_id;
        let origin = Arc::new(HoverOrigin {
            session,
            server: self.server,
            project: from.project.clone(),
            home: from.home.clone(),
            path: path.to_path_buf(),
            position,
            unsaved: from.unsaved.clone(),
            files: Arc::clone(&from.files),
        });
        self.hover = Some(Arc::clone(&origin));

        // 问完就关掉，clangd 会先答完再关。
        let is_closed = !self.can_read(path);
        if is_closed {
            self.notify::<DidOpenTextDocument>(lsp_types::DidOpenTextDocumentParams {
                text_document: lsp_types::TextDocumentItem::new(
                    document.uri.clone(),
                    language_id_for_path(path).to_string(),
                    0,
                    file.rope().to_string(),
                ),
            });
        }
        let kind = LspRequestKind::Hover {
            session,
            origin: Some(Arc::clone(&origin)),
        };
        let params = lsp_types::HoverParams {
            text_document_position_params: at.clone(),
            work_done_progress_params: Default::default(),
        };
        self.request::<request::HoverRequest>(kind, params);
        let kind = LspRequestKind::HoverSymbol {
            origin: Arc::clone(&origin),
        };
        self.request::<request::GotoDefinition>(kind, definition_params(at.clone()));
        if is_closed {
            // 趁文件开着一起问了；它要先解析这个文件，多等一会儿。
            let until = Instant::now() + 2 * MAX_USAGES_WAIT;
            let kind = LspRequestKind::HoverUsages {
                origin,
                defined: None,
                until,
            };
            self.request::<request::References>(kind, reference_params(at, false));
            self.notify::<DidCloseTextDocument>(lsp_types::DidCloseTextDocumentParams {
                text_document: document,
            });
        }
    }

    /// clangd 只回答打开着的文件，别的服务器会自己去读。
    fn can_read(&self, path: &Path) -> bool {
        self.server != LspServerKind::Clangd || self.doc_versions.contains_key(path)
    }

    /// 知道悬停的是什么了，再问它用到的类型、实现和用在哪里。
    pub fn request_hover_details(&mut self, session: i32, questions: SymbolQuestions) {
        // 答复来的路上，鼠标可能已经移走了。
        let origin = self
            .hover
            .clone()
            .filter(|origin| origin.session == session);
        let Some(origin) = origin else {
            return;
        };
        let Some(url) = path_to_url(&origin.path) else {
            return;
        };
        let document = TextDocumentIdentifier::new(url);
        let at = TextDocumentPositionParams::new(document, position_to_lsp(origin.position));
        // 读不到声明所在的文件时，只能问值的类型。
        let is_readable = self.can_read(&questions.path);
        let asks_value = questions.value_type || !questions.type_names.is_empty() && !is_readable;
        // 点到了没打开的文件里，能问的那时已经一起问了。
        if !self.can_read(&origin.path) {
            return;
        }
        if asks_value {
            let origin = Arc::clone(&origin);
            let kind = LspRequestKind::HoverType { origin, order: 0 };
            self.request::<request::GotoTypeDefinition>(kind, definition_params(at.clone()));
        } else if let Some(url) = path_to_url(&questions.path) {
            for (order, position) in questions.type_names.into_iter().enumerate() {
                let origin = Arc::clone(&origin);
                let document = TextDocumentIdentifier::new(url.clone());
                let at = TextDocumentPositionParams::new(document, position_to_lsp(position));
                let kind = LspRequestKind::HoverType { origin, order };
                self.request::<request::GotoDefinition>(kind, definition_params(at));
            }
        }
        if questions.implementation && self.name() != "pyright" {
            let kind = LspRequestKind::HoverImplementation {
                session,
                max_lines: IMPLEMENTATION_LINES,
                origin: Some(Arc::clone(&origin)),
                defined: Some((questions.path.clone(), questions.line)),
            };
            self.request::<request::GotoImplementation>(kind, definition_params(at.clone()));
        }
        if questions.usages && self.finds_usages_quickly() {
            // ty 把每次赋值都当成声明，不算在引用里；那就连声明一起要，再去掉定义本身。
            let with_declarations = self.server == LspServerKind::Python;
            let kind = LspRequestKind::HoverUsages {
                origin,
                defined: with_declarations.then_some((questions.path, questions.line)),
                until: Instant::now() + MAX_USAGES_WAIT,
            };
            self.request::<request::References>(kind, reference_params(at, with_declarations));
        }
    }

    pub fn cancel_hover(&mut self) {
        self.hover = None;
        self.cancel(LspRequestKind::is_hover);
    }

    /// 用在哪里查得太久就算了。
    pub(super) fn give_up_slow_usages(&mut self) {
        self.cancel(|kind| match kind {
            LspRequestKind::HoverUsages { until, .. } => Instant::now() > *until,
            _ => false,
        });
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
        self.request::<request::References>(LspRequestKind::References, reference_params(at, true));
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

fn reference_params(
    at: TextDocumentPositionParams,
    include_declaration: bool,
) -> lsp_types::ReferenceParams {
    lsp_types::ReferenceParams {
        text_document_position: at,
        context: lsp_types::ReferenceContext {
            include_declaration,
        },
        work_done_progress_params: Default::default(),
        partial_result_params: Default::default(),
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
