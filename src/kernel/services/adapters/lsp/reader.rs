//! 读服务器发来的消息，变成动作派发出去。每个服务器一个线程。

use super::answers::{action_for, command_to_ask_again, command_to_ask_later};
use super::convert::{diagnostics_from_params, server_capabilities_from_lsp};
use super::process::Outbox;
use super::requests::{InFlightRequests, LspRequestKind};
use super::{convert, lock};
use crate::kernel::lsp_status::{LspProgressUpdate, LspServerPhase};
use crate::kernel::services::ports::{LspPositionEncoding, LspServerKind};
use crate::kernel::services::KernelServiceContext;
use crate::kernel::Action;
use lsp_server::{ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{self, Notification as _};
use lsp_types::request::{self, Request as _};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use std::cell::Cell;
use std::io::BufReader;
use std::path::PathBuf;
use std::process::ChildStdout;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub(super) struct Reader {
    pub(super) name: &'static str,
    pub(super) server: LspServerKind,
    pub(super) root: PathBuf,
    pub(super) ctx: KernelServiceContext,
    pub(super) init_id: RequestId,
    pub(super) outbox: Arc<Mutex<Outbox>>,
    pub(super) in_flight: Arc<Mutex<InFlightRequests>>,
    pub(super) exiting: Arc<AtomicBool>,
    pub(super) workspace_folder: lsp_types::WorkspaceFolder,
    /// 握手时定下来的，这个服务器怎么数列。
    pub(super) encoding: Cell<LspPositionEncoding>,
    /// 服务器说工程还没加载完。
    pub(super) is_loading: Cell<bool>,
    /// clangd 还在后台建索引，没看过的文件里用到的它不知道。
    pub(super) is_indexing: Cell<bool>,
}

/// rust-analyzer 自己加的通知，协议里没有。
const SERVER_STATUS: &str = "experimental/serverStatus";
/// clangd 报告建索引的进度时用的名字。
const CLANGD_INDEXING: &str = "backgroundIndexProgress";

#[derive(Deserialize)]
struct ServerStatus {
    /// 没有正在加载的东西了。
    quiescent: bool,
}

impl Reader {
    pub(super) fn run(self, stdout: ChildStdout) {
        let mut stdout = BufReader::new(stdout);
        loop {
            match Message::read(&mut stdout) {
                Ok(Some(Message::Request(request))) => {
                    let response = self.answer_server(request);
                    lock(&self.outbox).send_now(Message::Response(response));
                }
                Ok(Some(Message::Notification(notification))) => self.on_notification(notification),
                Ok(Some(Message::Response(response))) => self.on_response(response),
                Ok(None) => break,
                Err(err) => {
                    tracing::warn!(%err, "lsp read failed");
                    break;
                }
            }
        }
        self.fail();
    }

    fn fail(&self) {
        lock(&self.outbox).fail();
        // 我们自己要求关闭的不算：重新配置时新进程已经在启动，旧进程的退出不能盖掉它的状态。
        if !self.exiting.load(Ordering::Relaxed) {
            self.report_phase(LspServerPhase::Stopped);
        }
    }

    fn report_phase(&self, phase: LspServerPhase) {
        self.ctx.dispatch(Action::LspServerPhase {
            name: self.name,
            server: self.server,
            root: self.root.clone(),
            phase,
        });
    }

    pub(super) fn on_response(&self, response: Response) {
        if response.id == self.init_id {
            return self.on_initialized(response);
        }
        // 被新请求顶替的已经不在表里，它的答复就不用管了。
        let Some(kind) = lock(&self.in_flight).remove(&response.id) else {
            return;
        };
        if matches!(kind, LspRequestKind::Shutdown) {
            let exit = Notification::new(notification::Exit::METHOD.to_string(), ());
            return lock(&self.outbox).send_now(Message::Notification(exit));
        }
        let has_answer = !matches!(&response.result, None | Some(Value::Null))
            && response.result != Some(Value::Array(Vec::new()));
        let is_too_early = self.is_loading.get() && !has_answer;
        if let Some(command) = command_to_ask_later(&kind).filter(|_| is_too_early) {
            return self.ctx.dispatch(Action::LspNotReadyToAnswer { command });
        }
        let mut failure = None;
        if let Some(err) = &response.error {
            let is_outdated = err.code == ErrorCode::ContentModified as i32;
            if let Some(command) = command_to_ask_again(&kind).filter(|_| is_outdated) {
                return self.ctx.dispatch(Action::LspAnswerOutdated { command });
            }
            tracing::warn!(?kind, code = err.code, error = %err.message, "lsp request failed");
            let reason = err.message.lines().next().unwrap_or_default();
            let text = || format!("Language server: {reason}");
            failure = kind.is_asked_by_user().then(text);
        }
        let result = response.result.unwrap_or_default();
        let mut answer = action_for(kind, result, self.encoding.get());
        if let Some(Action::LspHoverUsages { usages, .. }) = &mut answer {
            usages.is_partial = self.is_loading.get() || self.is_indexing.get();
        }
        for action in answer.into_iter().chain(failure.map(Action::ShowNotice)) {
            self.ctx.dispatch(action);
        }
    }

    fn on_initialized(&self, response: Response) {
        if let Some(err) = response.error {
            tracing::error!(code = err.code, error = %err.message, "lsp initialize failed");
            return self.fail();
        }
        self.report_phase(LspServerPhase::Ready);
        if let Some(result) = parse::<lsp_types::InitializeResult>(response.result) {
            let capabilities = server_capabilities_from_lsp(&result.capabilities);
            self.encoding.set(capabilities.position_encoding);
            self.ctx.dispatch(Action::LspServerCapabilities {
                server: self.server,
                root: self.root.clone(),
                capabilities,
            });
        }
        lock(&self.outbox).finish_handshake();
    }

    pub(super) fn on_notification(&self, notification: Notification) {
        let params = Some(notification.params);
        match notification.method.as_str() {
            notification::PublishDiagnostics::METHOD => {
                if let Some((path, items)) = parse(params).and_then(diagnostics_from_params) {
                    self.ctx.dispatch(Action::LspDiagnostics { path, items });
                }
            }
            notification::Progress::METHOD => {
                if let Some(progress) = parse::<lsp_types::ProgressParams>(params) {
                    self.on_progress(progress);
                }
            }
            SERVER_STATUS => {
                if let Some(status) = parse::<ServerStatus>(params) {
                    self.is_loading.set(!status.quiescent);
                    self.ctx.dispatch(Action::LspLoading {
                        server: self.server,
                        root: self.root.clone(),
                        is_loading: !status.quiescent,
                    });
                }
            }
            notification::LogMessage::METHOD => {
                if let Some(log) = parse::<lsp_types::LogMessageParams>(params) {
                    tracing::debug!(message = %log.message, "lsp log message");
                }
            }
            method => tracing::debug!(method, "lsp notification ignored"),
        }
    }

    fn on_progress(&self, progress: lsp_types::ProgressParams) {
        let token = match progress.token {
            lsp_types::NumberOrString::Number(number) => number.to_string(),
            lsp_types::NumberOrString::String(text) => text,
        };
        let lsp_types::ProgressParamsValue::WorkDone(progress) = progress.value;
        let update = match progress {
            lsp_types::WorkDoneProgress::Begin(begin) => LspProgressUpdate::Begin {
                title: begin.title,
                message: begin.message,
                percentage: begin.percentage,
            },
            lsp_types::WorkDoneProgress::Report(report) => LspProgressUpdate::Report {
                message: report.message,
                percentage: report.percentage,
            },
            lsp_types::WorkDoneProgress::End(_) => LspProgressUpdate::End,
        };
        if token == CLANGD_INDEXING {
            self.is_indexing
                .set(!matches!(update, LspProgressUpdate::End));
        }
        self.ctx.dispatch(Action::LspProgress {
            server: self.server,
            root: self.root.clone(),
            token,
            update,
        });
    }

    /// 服务器反过来问我们的，都要答复，不然有的服务器会一直等。
    fn answer_server(&self, request: Request) -> Response {
        let Request { id, method, params } = request;
        match method.as_str() {
            request::WorkspaceConfiguration::METHOD => {
                let asked = parse::<lsp_types::ConfigurationParams>(Some(params));
                let items = asked.map_or(0, |asked| asked.items.len());
                Response::new_ok(id, vec![Value::Null; items])
            }
            request::ApplyWorkspaceEdit::METHOD => {
                let Some(asked) = parse::<lsp_types::ApplyWorkspaceEditParams>(Some(params)) else {
                    let code = ErrorCode::InvalidParams as i32;
                    return Response::new_err(id, code, "Invalid params".to_string());
                };
                let edit = convert::workspace_edit_from_lsp(asked.edit, self.encoding.get());
                if !edit.is_empty() {
                    self.ctx.dispatch(Action::LspApplyWorkspaceEdit { edit });
                }
                let applied = lsp_types::ApplyWorkspaceEditResponse {
                    applied: true,
                    failure_reason: None,
                    failed_change: None,
                };
                Response::new_ok(id, applied)
            }
            request::WorkspaceFoldersRequest::METHOD => {
                Response::new_ok(id, [&self.workspace_folder])
            }
            request::WorkDoneProgressCreate::METHOD
            | request::RegisterCapability::METHOD
            | request::UnregisterCapability::METHOD
            | request::ShowMessageRequest::METHOD => Response::new_ok(id, Value::Null),
            _ => {
                let code = ErrorCode::MethodNotFound as i32;
                Response::new_err(id, code, "Method not found".to_string())
            }
        }
    }
}

/// 内容不合规范时记一条日志，当作没有。
pub(super) fn parse<T: DeserializeOwned>(value: Option<Value>) -> Option<T> {
    serde_json::from_value::<Option<T>>(value?)
        .inspect_err(|err| tracing::warn!(%err, "malformed lsp message"))
        .ok()
        .flatten()
}
