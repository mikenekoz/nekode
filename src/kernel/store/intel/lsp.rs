use crate::kernel::editor::{EditorTabState, TabDiagnostics};
use crate::kernel::language::adapter::adapter_for_tab;
use crate::kernel::language::{
    adapter_for, CompletionContext, CompletionNormalizationSnapshot, HoverSectionModel,
    LanguageRuntimeContext,
};
use crate::kernel::services::ports::lsp::{
    char_at_position, edits_back_to_front, position_at_char,
};
use crate::kernel::services::ports::{
    LspClientKey, LspCommand, LspCompletionItem, LspFoldingRange, LspHoverPayload,
    LspHoverPreviewPayload, LspInlayHint, LspInsertTextFormat, LspPosition, LspPositionEncoding,
    LspRange, LspResourceOp, LspServerCapabilities, LspServerKind, LspSignatureHelpPayload,
    LspTextEdit, LspWorkspaceEdit, LspWorkspaceFileEdit,
};
use crate::kernel::state::{EditorTarget, HoverPopupState};
use crate::kernel::{Action, AppState, EditorAction, Effect, FocusTarget, OverlayKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::super::util::{find_open_tab, open_tabs_for_path, resolve_renamed_path};
use super::super::DispatchResult;
use super::completion::{
    filter_completion_items, language_runtime_context, normalize_completion_record,
    sort_completion_items,
};

fn runtime_context<'a>(state: &'a AppState, tab: &'a EditorTabState) -> LanguageRuntimeContext<'a> {
    language_runtime_context(state, tab, adapter_for_tab(tab).syntax().syntax_facts(tab))
}

fn hover_preview(state: &AppState, payload: LspHoverPreviewPayload) -> Option<HoverSectionModel> {
    let tab = state.active_tab()?;
    let body = adapter_for_tab(tab).hover_protocol().normalize_hover(
        &runtime_context(state, tab),
        &LspHoverPayload {
            blocks: payload.blocks,
            range: None,
        },
    )?;
    Some(HoverSectionModel {
        title: payload.title.trim().to_string(),
        body,
    })
}

/// 缓冲区里 `(行, 列)` 处的 LSP 位置。
pub(in crate::kernel::store) fn tab_position(
    tab: &EditorTabState,
    pos: (usize, usize),
    encoding: LspPositionEncoding,
) -> LspPosition {
    position_at_char(tab.buffer.rope(), tab.buffer.pos_to_char(pos), encoding)
}

/// 只要屏幕上这几行的 inlay hint。
pub(in crate::kernel::store) fn inlay_hints_request(
    tab: &EditorTabState,
    path: &Path,
    encoding: LspPositionEncoding,
) -> Effect {
    let rope = tab.buffer.rope();
    let start_line = tab.viewport.line_offset.min(rope.len_lines() - 1);
    let end_line = start_line + tab.viewport.height.max(1);
    let end = if end_line < rope.len_lines() {
        LspPosition {
            line: end_line as u32,
            character: 0,
        }
    } else {
        position_at_char(rope, rope.len_chars(), encoding)
    };
    Effect::LspInlayHintsRequest {
        path: path.to_path_buf(),
        version: tab.edit_version,
        range: LspRange {
            start: LspPosition {
                line: start_line as u32,
                character: 0,
            },
            end,
        },
    }
}

pub(in crate::kernel::store) fn folding_range_request(tab: &EditorTabState, path: &Path) -> Effect {
    Effect::LspFoldingRangeRequest {
        path: path.to_path_buf(),
        version: tab.edit_version,
    }
}

/// 标签页刚显示出来时要向服务器要的东西；服务器不支持的不发。
fn requests_on_show(
    tab: &EditorTabState,
    path: &Path,
    capabilities: &LspServerCapabilities,
) -> impl Iterator<Item = Effect> {
    let inlay_hints = capabilities
        .inlay_hints
        .then(|| inlay_hints_request(tab, path, capabilities.position_encoding));
    let folding = capabilities
        .folding_range
        .then(|| folding_range_request(tab, path));
    inlay_hints.into_iter().chain(folding)
}

/// 按行分组，行内按列排好。
fn inlay_hint_lines(
    hints: &[LspInlayHint],
    start_line: usize,
    line_count: usize,
) -> Vec<Vec<String>> {
    let mut lines = vec![Vec::new(); line_count];
    for hint in hints {
        let line = (hint.position.line as usize).checked_sub(start_line);
        let Some(line) = line.and_then(|line| lines.get_mut(line)) else {
            continue;
        };
        let left = if hint.padding_left { " " } else { "" };
        let right = if hint.padding_right { " " } else { "" };
        line.push((
            hint.position.character,
            format!("{left}{}{right}", hint.label),
        ));
    }
    lines
        .into_iter()
        .map(|mut line| {
            line.sort();
            line.into_iter().map(|(_, text)| text).collect()
        })
        .collect()
}

fn end_line_exclusive_from_range(range: &LspRange) -> usize {
    let end_line = range.end.line as usize;
    if range.end.character == 0 {
        end_line
    } else {
        end_line.saturating_add(1)
    }
}

/// 值不同才写入，返回是否写了。
fn update<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let changed = *slot != value;
    if changed {
        *slot = value;
    }
    changed
}

impl super::super::Store {
    pub(in crate::kernel::store) fn schedule_lsp_requests_for_opened_file(
        &self,
        pane: usize,
        path: &Path,
        effects: &mut Vec<Effect>,
    ) {
        let tab = self.state.editor.pane(pane).and_then(|p| p.active_tab());
        if let Some((tab, capabilities)) = tab.zip(self.state.lsp_capabilities(path)) {
            effects.extend(requests_on_show(tab, path, capabilities));
        }
    }

    pub(in crate::kernel::store) fn apply_workspace_edit(
        &mut self,
        edit: LspWorkspaceEdit,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let LspWorkspaceEdit {
            changes,
            resource_ops,
        } = edit;
        let mut pending_file_edits: Vec<LspWorkspaceFileEdit> = Vec::new();
        let mut any_changed = false;
        let mut open_paths_changed = false;
        let encoding = self
            .active_editor_file_path()
            .map(|path| self.state.lsp_position_encoding(&path))
            .unwrap_or_default();

        let mut rename_forward: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut rename_backward: HashMap<PathBuf, PathBuf> = HashMap::new();
        for op in &resource_ops {
            if let LspResourceOp::RenameFile {
                old_path, new_path, ..
            } = op
            {
                rename_forward.insert(old_path.clone(), new_path.clone());
                rename_backward.insert(new_path.clone(), old_path.clone());
            }
        }

        for mut file_edit in changes {
            if file_edit.edits.is_empty() {
                continue;
            }

            let mut targets = open_tabs_for_path(&self.state.editor, &file_edit.path);
            if let Some(old_path) = rename_backward.get(&file_edit.path) {
                targets.extend(open_tabs_for_path(&self.state.editor, old_path));
            }
            if let Some(new_path) = rename_forward.get(&file_edit.path) {
                targets.extend(open_tabs_for_path(&self.state.editor, new_path));
            }
            targets.sort_unstable();
            targets.dedup();
            if targets.is_empty() {
                file_edit.path = resolve_renamed_path(file_edit.path, &rename_forward);
                pending_file_edits.push(file_edit);
                continue;
            }

            let edits = edits_back_to_front(&file_edit.edits);
            for (pane, tab_index) in targets {
                for edit in &edits {
                    let tab = self
                        .state
                        .editor
                        .pane(pane)
                        .and_then(|pane_state| pane_state.tabs.get(tab_index));
                    let Some(tab) = tab else {
                        continue;
                    };
                    let rope = tab.buffer.rope();
                    let byte_at =
                        |position| rope.char_to_byte(char_at_position(rope, position, encoding));
                    let (changed, editor_effects) =
                        self.state
                            .editor
                            .dispatch_action(EditorAction::ApplyTextEditToTab {
                                pane,
                                tab_index,
                                start_byte: byte_at(edit.range.start),
                                end_byte: byte_at(edit.range.end),
                                text: edit.new_text.clone(),
                            });
                    effects.extend(editor_effects);
                    any_changed |= changed;
                }
            }
        }

        for op in &resource_ops {
            let LspResourceOp::RenameFile {
                old_path, new_path, ..
            } = op
            else {
                continue;
            };

            for pane in &mut self.state.editor.panes {
                for tab in &mut pane.tabs {
                    if tab.path.as_ref() == Some(old_path) {
                        tab.set_path(new_path.clone());
                        open_paths_changed = true;
                    }
                }
            }
        }

        if open_paths_changed {
            self.state.editor.open_paths_version =
                self.state.editor.open_paths_version.saturating_add(1);
        }

        if !resource_ops.is_empty() || !pending_file_edits.is_empty() {
            effects.push(Effect::ApplyFileEdits {
                position_encoding: encoding,
                resource_ops,
                edits: pending_file_edits,
            });
        }

        any_changed || open_paths_changed
    }

    /// 更新悬停浮层。`session` 比当前的旧就丢掉；是新一次悬停则先清掉上一次的内容。
    fn update_hover(
        &mut self,
        session: i32,
        update: impl FnOnce(&mut HoverPopupState),
    ) -> DispatchResult {
        let hover = &mut self.state.ui.hover;
        if session < hover.session {
            return DispatchResult::changed(false);
        }
        let before = hover.clone();
        if session != hover.session {
            *hover = HoverPopupState {
                session,
                problems: hover.problems.take(),
                ..Default::default()
            };
        }
        update(hover);
        DispatchResult::changed(*hover != before)
    }

    fn handle_server_capabilities(
        &mut self,
        server: LspServerKind,
        root: PathBuf,
        capabilities: LspServerCapabilities,
    ) -> DispatchResult {
        let key = LspClientKey { server, root };
        if self.state.lsp.server_capabilities.get(&key) == Some(&capabilities) {
            return DispatchResult::changed(false);
        }

        // 等到知道服务器会什么再要，免得初始化期间排进一堆它不支持的请求（pyright 常见）。
        let mut effects = Vec::new();
        for tab in self
            .state
            .editor
            .panes
            .iter()
            .filter_map(|pane| pane.active_tab())
        {
            let Some(path) = tab.path.as_deref() else {
                continue;
            };
            if self.state.lsp_client_key(path).as_ref() == Some(&key) {
                effects.extend(requests_on_show(tab, path, &capabilities));
            }
        }
        self.state.lsp.server_capabilities.insert(key, capabilities);
        DispatchResult {
            effects,
            state_changed: true,
        }
    }

    fn handle_inlay_hints(
        &mut self,
        path: PathBuf,
        version: u64,
        range: LspRange,
        hints: Vec<LspInlayHint>,
    ) -> DispatchResult {
        let start_line = range.start.line as usize;
        let end_line_exclusive = end_line_exclusive_from_range(&range);
        if end_line_exclusive <= start_line {
            return DispatchResult::changed(false);
        }

        let mut snapshot = None;
        let mut changed = false;
        for tab in self.state.editor.tabs_at_mut(&path, version) {
            let lines = snapshot.get_or_insert_with(|| {
                inlay_hint_lines(&hints, start_line, end_line_exclusive - start_line)
            });
            changed |=
                tab.set_inlay_hints_from_slice(version, start_line, end_line_exclusive, lines);
        }

        DispatchResult::changed(changed)
    }

    fn handle_folding_ranges(
        &mut self,
        path: PathBuf,
        version: u64,
        ranges: Vec<LspFoldingRange>,
    ) -> DispatchResult {
        let mut changed = false;
        for tab in self.state.editor.tabs_at_mut(&path, version) {
            changed |= tab.set_folding_ranges_from_slice(version, &ranges);
        }

        DispatchResult::changed(changed)
    }

    fn handle_completion(
        &mut self,
        items: Vec<LspCompletionItem>,
        is_incomplete: bool,
    ) -> DispatchResult {
        let Some(req) = self.state.ui.completion.pending_request.clone() else {
            return DispatchResult::changed(false);
        };

        let tab = self
            .state
            .editor
            .pane(req.pane)
            .and_then(|pane| pane.active_tab())
            .filter(|tab| tab.path.as_ref() == Some(&req.path) && tab.edit_version >= req.version);
        let Some(tab) = tab else {
            return DispatchResult::changed(self.state.ui.completion.close());
        };

        let adapter = adapter_for_tab(tab);
        let protocol = adapter.completion_protocol();
        let runtime = runtime_context(&self.state, tab);
        let items = if items.is_empty() {
            protocol.fallback_completion_items(&runtime)
        } else {
            items
        };
        if items.is_empty() {
            return DispatchResult::changed(self.state.ui.completion.close());
        }

        let mut all_items = items
            .into_iter()
            .map(|raw| normalize_completion_record(&runtime, protocol, raw))
            .collect::<Vec<_>>();
        sort_completion_items(&mut all_items, &self.completion_ranker, tab.language());

        // 筛选只看语法，不用再借着整个 `state`。
        let runtime = LanguageRuntimeContext::new(tab.language(), tab, runtime.syntax);
        self.state.ui.hover.clear();
        let completion = &mut self.state.ui.completion;
        let selected_id = completion
            .selected_item()
            .filter(|_| completion.selection_locked)
            .map(|item| item.id);
        completion.all_items = all_items;
        completion.filtered_prefix = None;
        filter_completion_items(completion, &runtime, adapter.interaction(), selected_id);
        completion.request = Some(req);
        completion.pending_request = None;
        completion.is_incomplete = is_incomplete;
        completion.resolve_inflight = None;
        completion.session_started_at = Some(Instant::now());

        DispatchResult {
            effects: Vec::from_iter(completion.resolve_selected()),
            state_changed: true,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_completion_resolved(
        &mut self,
        id: u64,
        detail: Option<String>,
        documentation: Option<String>,
        insert_text: Option<String>,
        insert_text_format: Option<LspInsertTextFormat>,
        insert_range: Option<LspRange>,
        replace_range: Option<LspRange>,
        additional_text_edits: Vec<LspTextEdit>,
        command: Option<LspCommand>,
    ) -> DispatchResult {
        let completion = &mut self.state.ui.completion;
        let was_inflight = completion
            .resolve_inflight
            .take_if(|inflight| *inflight == id);
        let mut changed = was_inflight.is_some();

        let Some(idx) = completion.index_of_id(id) else {
            return DispatchResult::changed(changed);
        };
        let item = &mut completion.all_items[idx].raw;
        let mut item_changed = item.data.take().is_some();
        if detail.is_some() {
            item_changed |= update(&mut item.detail, detail);
        }
        if documentation.is_some() {
            item_changed |= update(&mut item.documentation, documentation);
        }
        if let Some(text) = insert_text {
            item_changed |= update(&mut item.insert_text, text);
        }
        if let Some(format) = insert_text_format {
            item_changed |= update(&mut item.insert_text_format, format);
        }
        if insert_range.is_some() {
            item_changed |= update(&mut item.insert_range, insert_range);
        }
        if replace_range.is_some() {
            item_changed |= update(&mut item.replace_range, replace_range);
        }
        if item.additional_text_edits.is_empty() {
            item_changed |= update(&mut item.additional_text_edits, additional_text_edits);
        }
        if item.command.is_none() {
            item_changed |= update(&mut item.command, command);
        }
        if !item_changed {
            return DispatchResult::changed(changed);
        }

        let raw = item.clone();
        let request = self.state.ui.completion.request.as_ref();
        let open_tab = request
            .and_then(|req| find_open_tab(&self.state.editor, req.pane, &req.path))
            .and_then(|(pane, index)| self.state.editor.pane(pane)?.tabs.get(index));
        let entry = match open_tab {
            Some(tab) => adapter_for_tab(tab)
                .completion_protocol()
                .normalize_completion(&CompletionContext::live(
                    runtime_context(&self.state, tab),
                    &raw,
                )),
            None => {
                let snapshot = request
                    .map(|req| req.normalization.clone())
                    .unwrap_or_else(|| CompletionNormalizationSnapshot::detached(None));
                adapter_for(snapshot.language)
                    .completion_protocol()
                    .normalize_completion(&CompletionContext::snapshot(snapshot, &raw))
            }
        };
        let completion = &mut self.state.ui.completion;
        completion.all_items[idx].entry = entry;
        changed |= completion.visible_indices.contains(&idx);
        DispatchResult::changed(changed)
    }

    fn handle_signature_help(&mut self, payload: LspSignatureHelpPayload) -> DispatchResult {
        let Some(req) = self.state.ui.signature_help.request.clone() else {
            return DispatchResult::changed(false);
        };

        let next_model = self
            .state
            .editor
            .pane(req.pane)
            .and_then(|pane| pane.active_tab())
            .filter(|tab| tab.path.as_ref() == Some(&req.path) && tab.edit_version >= req.version)
            .and_then(|tab| {
                adapter_for_tab(tab)
                    .signature_help_protocol()
                    .normalize_signature_help(&runtime_context(&self.state, tab), &payload)
            });

        let Some(next_model) = next_model else {
            return DispatchResult::changed(self.state.ui.signature_help.close());
        };

        let popup = &mut self.state.ui.signature_help;
        let mut changed = update(&mut popup.visible, true);
        changed |= update(&mut popup.model, Some(next_model));
        DispatchResult::changed(changed)
    }

    /// 刚打开的文件可能早就有诊断（例如工程检查的结果），立刻标出来。
    pub(in crate::kernel::store) fn show_known_problems(&mut self, path: &Path) {
        // 已有标记的标签页不动：那些位置跟着编辑走，比列表里的新。
        let unmarked = self
            .state
            .editor
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .any(|tab| tab.path.as_deref() == Some(path) && tab.diagnostics().items().is_empty());
        if unmarked && !self.state.problems.for_path(path).is_empty() {
            self.mark_tabs_with_problems(path);
        }
    }

    fn mark_tabs_with_problems(&mut self, path: &Path) -> bool {
        let is_open = self
            .state
            .editor
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .any(|tab| tab.path.as_deref() == Some(path));
        if !is_open {
            return false;
        }
        let encoding = self.state.lsp_position_encoding(path);
        let problems = self.state.problems.for_path(path);
        let mut changed = false;
        for tab in self
            .state
            .editor
            .panes
            .iter_mut()
            .flat_map(|pane| &mut pane.tabs)
            .filter(|tab| tab.path.as_deref() == Some(path))
        {
            let next = TabDiagnostics::from_problems(tab.buffer.rope(), problems, encoding);
            changed |= *tab.diagnostics() != next;
            tab.set_diagnostics(next);
        }
        changed
    }

    pub(in crate::kernel::store) fn hover_problems_at(&mut self, char_offset: usize) -> bool {
        let problems = self
            .state
            .active_tab()
            .and_then(|tab| tab.diagnostics().text_at(char_offset));
        update(&mut self.state.ui.hover.problems, problems)
    }

    pub(in crate::kernel::store) fn go_to_problem(&mut self, forward: bool) -> DispatchResult {
        let pane = self.state.ui.editor_layout.active_pane;
        let target = self.state.active_tab().and_then(|tab| {
            let cursor = tab.buffer.pos_to_char(tab.buffer.cursor());
            let problem = tab.diagnostics().next_from(cursor, forward)?;
            Some(tab.buffer.rope().char_to_byte(problem.start))
        });
        let Some(byte_offset) = target else {
            return DispatchResult::changed(false);
        };
        let focused = std::mem::replace(&mut self.state.ui.focus, FocusTarget::Editor);
        let (moved, effects) = self
            .state
            .editor
            .dispatch_action(EditorAction::GotoByteOffset { pane, byte_offset });
        DispatchResult {
            effects,
            state_changed: moved || focused != FocusTarget::Editor,
        }
    }

    pub(in crate::kernel::store) fn reduce_lsp_action(&mut self, action: Action) -> DispatchResult {
        match action {
            Action::LspDiagnostics { path, items } => {
                let listed = self.state.problems.update_path(path.clone(), items);
                // 列表没变也要重放：标记可能已随编辑移动，以服务器最新给的位置为准。
                let marked = self.mark_tabs_with_problems(&path);
                DispatchResult::changed(listed || marked)
            }
            Action::HoverProblemsAt { char_offset } => {
                DispatchResult::changed(self.hover_problems_at(char_offset))
            }
            Action::LspHoverClear => DispatchResult::changed(self.state.ui.hover.clear()),
            Action::LspHoverResponse { session, payload } => {
                let model = self.state.active_tab().and_then(|tab| {
                    adapter_for_tab(tab)
                        .hover_protocol()
                        .normalize_hover(&runtime_context(&self.state, tab), &payload)
                });
                self.update_hover(session, |hover| hover.model = model)
            }
            Action::LspHoverImplementationPreview { session, payload } => {
                let preview = hover_preview(&self.state, payload);
                self.update_hover(session, |hover| hover.implementation_preview = preview)
            }
            Action::LspHoverDefinitionPreview { session, payload } => {
                let preview = hover_preview(&self.state, payload);
                self.update_hover(session, |hover| hover.definition_preview = preview)
            }
            Action::LspDefinition { path, line, column } => {
                self.open_location(path, EditorTarget::Lsp { line, column })
            }
            Action::LspReferences { mut items } => {
                items.sort();
                items.dedup();
                let mut changed = self.state.locations.set_items(items);
                changed |= self.open_overlay(OverlayKind::Locations);

                DispatchResult::changed(changed)
            }
            Action::LspCodeActions { items } => {
                let mut changed = self.state.code_actions.set_items(items);
                changed |= self.open_overlay(OverlayKind::CodeActions);

                DispatchResult::changed(changed)
            }
            Action::LspSymbols { items } => {
                let mut changed = self.state.symbols.set_items(items);
                changed |= self.open_overlay(OverlayKind::Symbols);

                DispatchResult::changed(changed)
            }
            Action::LspServerCapabilities {
                server,
                root,
                capabilities,
            } => self.handle_server_capabilities(server, root, capabilities),
            Action::LspInlayHints {
                path,
                version,
                range,
                hints,
            } => self.handle_inlay_hints(path, version, range, hints),
            Action::LspFoldingRanges {
                path,
                version,
                ranges,
            } => self.handle_folding_ranges(path, version, ranges),
            Action::LspCompletion {
                items,
                is_incomplete,
            } => self.handle_completion(items, is_incomplete),
            Action::LspCompletionResolved {
                id,
                detail,
                documentation,
                insert_text,
                insert_text_format,
                insert_range,
                replace_range,
                additional_text_edits,
                command,
            } => self.handle_completion_resolved(
                id,
                detail,
                documentation,
                insert_text,
                insert_text_format,
                insert_range,
                replace_range,
                additional_text_edits,
                command,
            ),
            Action::LspSignatureHelp { payload } => self.handle_signature_help(payload),
            Action::LspApplyWorkspaceEdit { edit } => {
                let mut effects = Vec::new();
                let changed = self.apply_workspace_edit(edit, &mut effects);
                DispatchResult {
                    effects,
                    state_changed: changed,
                }
            }
            _ => unreachable!("non-lsp action passed to reduce_lsp_action"),
        }
    }
}
