use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::core::Command;
use crate::kernel::completion::CodeContext;
use crate::kernel::editor::EditorTabState;
use crate::kernel::lsp_registry::is_lsp_source_path;
use crate::kernel::services::ports::{
    LspCompletionTriggerContext, LspPosition, LspRange, LspServerCapabilities,
};
use crate::kernel::state::PopupRequest;
use crate::kernel::{Effect, InputDialogKind, OverlayKind};

use super::intel::completion::refresh_completion_items;
use super::intel::lsp::{folding_range_request, inlay_hints_request, tab_position};
use super::DispatchResult;

/// 结果在这段时间内可以直接复用，不必再问服务器。
const COMPLETION_REUSE_WINDOW: Duration = Duration::from_secs(2);

type Feature = fn(&LspServerCapabilities) -> bool;

/// 光标处的一次 LSP 请求要带的信息。
pub(super) struct LspTarget {
    pub pane: usize,
    pub path: PathBuf,
    pub version: u64,
    pub position: LspPosition,
}

impl LspTarget {
    pub(super) fn popup_request(&self) -> PopupRequest {
        PopupRequest {
            pane: self.pane,
            path: self.path.clone(),
            version: self.version,
        }
    }
}

impl super::Store {
    /// 当前标签页，前提是它归语言服务器管。
    fn lsp_tab(&self) -> Option<(&EditorTabState, &Path)> {
        let tab = self.state.active_tab()?;
        let path = tab
            .path
            .as_deref()
            .filter(|path| is_lsp_source_path(path))?;
        Some((tab, path))
    }

    /// 服务器还没就绪时先当作支持，请求会排队等它。
    fn lsp_supports(&self, path: &Path, feature: Feature) -> bool {
        self.state.lsp_capabilities(path).is_none_or(feature)
    }

    pub(super) fn lsp_target(&self, feature: Feature) -> Option<LspTarget> {
        let (tab, path) = self.lsp_tab()?;
        let capabilities = self.state.lsp_capabilities(path);
        if !capabilities.is_none_or(feature) {
            return None;
        }
        let encoding = capabilities
            .map(|capabilities| capabilities.position_encoding)
            .unwrap_or_default();
        Some(LspTarget {
            pane: self.state.ui.editor_layout.active_pane,
            path: path.to_path_buf(),
            version: tab.edit_version,
            position: tab_position(tab, tab.buffer.cursor(), encoding),
        })
    }

    /// 用户要的功能这个文件用不了时，说明原因。
    pub(super) fn why_unavailable(&self, command: &Command) -> Option<String> {
        let (name, feature): (_, Feature) = match command {
            Command::LspDefinition => ("go to definition", |c| c.definition),
            Command::LspReferences => ("find references", |c| c.references),
            Command::LspCodeAction => ("code actions", |c| c.code_action),
            Command::LspDocumentSymbols => ("document symbols", |c| c.document_symbols),
            Command::LspRename => ("rename", |c| c.rename),
            Command::LspFormat => ("formatting", |c| c.format),
            Command::LspFormatSelection => ("formatting", |c| c.format || c.range_format),
            _ => return None,
        };
        let path = self.state.active_tab()?.path.as_deref();
        match path.filter(|path| is_lsp_source_path(path)) {
            Some(path) if self.lsp_supports(path, feature) => None,
            Some(_) => Some(format!("This language server has no support for {name}")),
            None => Some("No language server for this file".to_string()),
        }
    }

    pub(super) fn reduce_lsp_command(&mut self, command: Command) -> DispatchResult {
        if let Some(reason) = self.why_unavailable(&command) {
            return self.show_notice(reason);
        }
        match command {
            Command::LspHover => self.hover_at_cursor(),
            Command::LspCompletion => self.invoke_completion(),
            Command::LspDefinition => self
                .lsp_target(|c| c.definition)
                .map(
                    |LspTarget { path, position, .. }| Effect::LspDefinitionRequest {
                        path,
                        position,
                    },
                )
                .into(),
            Command::LspSignatureHelp => self.request_signature_help().into(),
            Command::LspFormat => self.format_request().into(),
            Command::LspFormatSelection => self.format_selection_request().into(),
            Command::LspRename => {
                let Some(target) = self.lsp_target(|c| c.rename) else {
                    return DispatchResult::changed(false);
                };
                self.open_input_dialog(
                    "Rename Symbol",
                    String::new(),
                    InputDialogKind::LspRename {
                        path: target.path,
                        position: target.position,
                    },
                )
            }
            Command::LspReferences => {
                let Some(target) = self.lsp_target(|c| c.references) else {
                    return DispatchResult::changed(false);
                };
                let mut state_changed = self.state.locations.clear();
                state_changed |= self.open_overlay(OverlayKind::Locations);
                DispatchResult {
                    effects: vec![Effect::LspReferencesRequest {
                        path: target.path,
                        position: target.position,
                    }],
                    state_changed,
                }
            }
            Command::LspCodeAction => {
                let Some(target) = self.lsp_target(|c| c.code_action) else {
                    return DispatchResult::changed(false);
                };
                let mut state_changed = self.state.code_actions.clear();
                state_changed |= self.open_overlay(OverlayKind::CodeActions);
                DispatchResult {
                    effects: vec![Effect::LspCodeActionRequest {
                        path: target.path,
                        position: target.position,
                    }],
                    state_changed,
                }
            }
            Command::LspDocumentSymbols => {
                let Some(target) = self.lsp_target(|c| c.document_symbols) else {
                    return DispatchResult::changed(false);
                };
                let mut state_changed = self.state.symbols.clear();
                self.state.symbols_are_global = false;
                state_changed |= self.open_overlay(OverlayKind::Symbols);
                DispatchResult {
                    effects: vec![Effect::LspDocumentSymbolsRequest { path: target.path }],
                    state_changed,
                }
            }
            Command::LspWorkspaceSymbols => {
                let servers = &self.state.lsp.server_capabilities;
                if !servers.is_empty() && !servers.values().any(|c| c.workspace_symbols) {
                    return DispatchResult::changed(false);
                }
                self.open_input_dialog(
                    "Workspace Symbols",
                    String::new(),
                    InputDialogKind::LspWorkspaceSymbols,
                )
            }
            Command::LspInlayHints => self
                .lsp_tab()
                .and_then(|(tab, path)| {
                    let capabilities = self.state.lsp_capabilities(path)?;
                    capabilities
                        .inlay_hints
                        .then(|| inlay_hints_request(tab, path, capabilities.position_encoding))
                })
                .into(),
            Command::LspFoldingRange => self
                .lsp_tab()
                .and_then(|(tab, path)| {
                    let capabilities = self.state.lsp_capabilities(path)?;
                    capabilities
                        .folding_range
                        .then(|| folding_range_request(tab, path))
                })
                .into(),
            _ => unreachable!("non-lsp command passed to reduce_lsp_command"),
        }
    }

    /// 诊断是本地就有的，先显示；服务器的说明随后补上。
    fn hover_at_cursor(&mut self) -> DispatchResult {
        let Some(tab) = self.state.active_tab() else {
            return DispatchResult::changed(false);
        };
        let cursor = tab.buffer.pos_to_char(tab.buffer.cursor());
        let state_changed = self.hover_problems_at(cursor);
        DispatchResult {
            effects: Vec::from_iter(self.hover_request()),
            state_changed,
        }
    }

    fn hover_request(&self) -> Option<Effect> {
        let (tab, path) = self.lsp_tab()?;
        let cursor = tab.buffer.cursor();
        let pos = tab.identifier_pos_at_or_before(cursor).unwrap_or(cursor);
        Some(Effect::LspHoverRequest {
            path: path.to_path_buf(),
            position: self.state.hover_position(tab, pos)?,
        })
    }

    fn format_request(&self) -> Option<Effect> {
        let (tab, path) = self.lsp_tab()?;
        self.lsp_supports(path, |c| c.format)
            .then(|| Effect::LspFormatRequest {
                path: path.to_path_buf(),
                indent: tab.indent_unit(),
            })
    }

    /// 没有选区，或服务器只会整篇格式化时，格式化整个文件。
    fn format_selection_request(&self) -> Option<Effect> {
        let (tab, path) = self.lsp_tab()?;
        let selection = tab.buffer.selection().filter(|sel| !sel.is_empty());
        let Some(selection) = selection.filter(|_| self.lsp_supports(path, |c| c.range_format))
        else {
            return self.format_request();
        };
        let encoding = self.state.lsp_position_encoding(path);
        let (start, end) = selection.range();
        Some(Effect::LspRangeFormatRequest {
            path: path.to_path_buf(),
            range: LspRange {
                start: tab_position(tab, start, encoding),
                end: tab_position(tab, end, encoding),
            },
            indent: tab.indent_unit(),
        })
    }

    /// 排版几行；服务器只会整篇排版时没有。
    pub(super) fn format_rows_request(&self, rows: RangeInclusive<usize>) -> Option<Effect> {
        let (tab, path) = self.lsp_tab()?;
        if !self.lsp_supports(path, |c| c.range_format) {
            return None;
        }
        let encoding = self.state.lsp_position_encoding(path);
        let end = (*rows.end(), tab.buffer.line_grapheme_len(*rows.end()));
        Some(Effect::LspRangeFormatRequest {
            path: path.to_path_buf(),
            range: LspRange {
                start: tab_position(tab, (*rows.start(), 0), encoding),
                end: tab_position(tab, end, encoding),
            },
            indent: tab.indent_unit(),
        })
    }

    /// 正显示着的内容先留着，新的到了再换，免得每打一个逗号就闪一下。
    pub(super) fn request_signature_help(&mut self) -> Option<Effect> {
        let target = self.lsp_target(|c| c.signature_help)?;
        self.state.ui.signature_help.request = Some(target.popup_request());
        Some(Effect::LspSignatureHelpRequest {
            path: target.path,
            position: target.position,
        })
    }

    fn invoke_completion(&mut self) -> DispatchResult {
        let Some(target) = self.lsp_target(|c| c.completion) else {
            return DispatchResult::changed(false);
        };
        let hover_closed = self.state.ui.hover.clear();

        let completion = &mut self.state.ui.completion;
        let can_reuse = completion.pending_request.is_none()
            && !completion.all_items.is_empty()
            && !completion.is_incomplete
            && completion
                .session_started_at
                .is_some_and(|started| started.elapsed() < COMPLETION_REUSE_WINDOW);
        let request = completion.request.as_ref().filter(|_| can_reuse);
        if let Some(tab) = request.and_then(|request| request.tab(&self.state.editor)) {
            let at = CodeContext::at_cursor(tab);
            let mut effects = Vec::new();
            let refreshed = refresh_completion_items(completion, &at, &mut effects);
            return DispatchResult {
                effects,
                state_changed: refreshed || hover_closed,
            };
        }

        // 已经显示着的候选先留着，新结果到了再替换，免得闪一下。
        if !completion.visible {
            completion.close();
        }
        let request = self.request_completion(target, LspCompletionTriggerContext::invoked());
        DispatchResult {
            effects: vec![request],
            state_changed: true,
        }
    }
}
