use crate::core::Command;
use crate::kernel::completion::{rules_for, CodeContext, CompletionItem};
use crate::kernel::editor::{EditorTabState, TabDiagnostics};
use crate::kernel::services::ports::lsp::{char_at_position, char_edits, position_at_char};
use crate::kernel::services::ports::{
    LspClientKey, LspCompletionItem, LspFoldingRange, LspHoverBlock, LspInlayHint, LspPosition,
    LspPositionEncoding, LspRange, LspResolvedCompletion, LspResourceOp, LspServerCapabilities,
    LspServerKind, LspSignatureHelpPayload, LspWorkspaceEdit, LspWorkspaceFileEdit,
};
use crate::kernel::state::{EditorTarget, HoverPopupState, HoverSection};
use crate::kernel::{Action, EditorAction, Effect};
use ropey::Rope;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::super::util::{open_tabs_for_path, resolve_renamed_path, update};
use super::super::DispatchResult;
use super::completion::{chosen_item, filter_completion_items, sort_completion_items};
use super::hover::hover_text;
use super::signature_help::{is_in_call, signature_text};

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

/// 按行分组，行内按列排好。提示都画在行尾，所以类型前面要写明是哪个变量的。
fn inlay_hint_lines(
    rope: &Rope,
    encoding: LspPositionEncoding,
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
        let name = if hint.label.starts_with(':') {
            name_before(rope, char_at_position(rope, hint.position, encoding))
        } else {
            String::new()
        };
        line.push((hint.position.character, name + &hint.label));
    }
    lines
        .into_iter()
        .map(|mut line| {
            line.sort();
            line.into_iter().map(|(_, text)| text).collect()
        })
        .collect()
}

/// 紧挨在 `char_offset` 前面的变量名；没有就是空的。
fn name_before(rope: &Rope, char_offset: usize) -> String {
    let before = rope.chars_at(char_offset).reversed();
    let mut name: Vec<char> = before
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect();
    name.reverse();
    name.into_iter().collect()
}

fn end_line_exclusive_from_range(range: &LspRange) -> usize {
    let end_line = range.end.line as usize;
    if range.end.character == 0 {
        end_line
    } else {
        end_line.saturating_add(1)
    }
}

impl super::super::Store {
    pub(in crate::kernel::store) fn schedule_lsp_requests_for_opened_file(
        &self,

        path: &Path,
        effects: &mut Vec<Effect>,
    ) {
        let tab = self.state.editor.pane.active_tab();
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
            encoding,
        } = edit;
        let mut pending_file_edits: Vec<LspWorkspaceFileEdit> = Vec::new();
        let mut any_changed = false;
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

        let mut changes_and_tabs = Vec::new();
        for file_edit in changes {
            if file_edit.edits.is_empty() {
                continue;
            }

            let mut targets = open_tabs_for_path(&self.state.editor, &file_edit.path);
            if let Some(old_path) = rename_backward.get(&file_edit.path) {
                targets.extend(open_tabs_for_path(&self.state.editor, old_path));
            }
            targets.sort_unstable();
            targets.dedup();
            let is_at = |version, tab: &usize| {
                let tab = self.state.editor.pane.tabs.get(*tab);
                tab.is_some_and(|tab| tab.edit_version == version)
            };
            let is_outdated = file_edit.version.is_some_and(|version| {
                targets.is_empty() || !targets.iter().all(|tab| is_at(version, tab))
            });
            if is_outdated {
                // 位置是照着旧内容算的，改下去会改错地方。
                let notice = "The text changed meanwhile, nothing applied".to_string();
                return self.show_notice(notice).state_changed;
            }
            changes_and_tabs.push((file_edit, targets));
        }

        for (mut file_edit, targets) in changes_and_tabs {
            if targets.is_empty() {
                file_edit.path = resolve_renamed_path(file_edit.path, &rename_forward);
                pending_file_edits.push(file_edit);
                continue;
            }

            for tab_index in targets {
                let Some(tab) = self.state.editor.pane.tabs.get(tab_index) else {
                    continue;
                };
                let action = EditorAction::ReplaceRanges {
                    tab_id: tab.id,
                    edits: char_edits(tab.buffer.rope(), &file_edit.edits, encoding),
                };
                let (changed, editor_effects) = self.state.editor.dispatch_action(action);
                effects.extend(editor_effects);
                any_changed |= changed;
            }
        }

        // 标签页的路径等磁盘上改好了名再改：改名可能失败。
        if !resource_ops.is_empty() || !pending_file_edits.is_empty() {
            effects.push(Effect::ApplyFileEdits {
                position_encoding: encoding,
                resource_ops,
                edits: pending_file_edits,
            });
        }

        any_changed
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
        let shown = self.state.active_tab();
        if let Some((tab, path)) = shown.and_then(|tab| Some((tab, tab.path.as_deref()?))) {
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

        let encoding = self.state.lsp_position_encoding(&path);
        let mut snapshot = None;
        let mut changed = false;
        for tab in self.state.editor.tabs_at_mut(&path, version) {
            let lines = snapshot.get_or_insert_with(|| {
                let line_count = end_line_exclusive - start_line;
                inlay_hint_lines(tab.buffer.rope(), encoding, &hints, start_line, line_count)
            });
            changed |= tab.set_inlay_hints(start_line, lines);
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

        let Some(tab) = req.tab(&self.state.editor) else {
            return DispatchResult::changed(self.state.ui.completion.close());
        };

        let at = CodeContext::at_cursor(tab);
        let items = if items.is_empty() {
            rules_for(tab.language()).fallback_items(&at)
        } else {
            items
        };
        if items.is_empty() {
            return DispatchResult::changed(self.state.ui.completion.close());
        }

        let can_resolve = self
            .state
            .lsp_capabilities(&req.path)
            .is_none_or(|c| c.completion_resolve);
        let mut all_items: Vec<CompletionItem> = items
            .into_iter()
            .map(|raw| CompletionItem::new(raw, &at, can_resolve))
            .collect();
        sort_completion_items(&mut all_items, &self.completion_ranker, tab.language());

        self.state.ui.hover.clear();
        let completion = &mut self.state.ui.completion;
        // 编号只在一份列表里有效，换了列表要按名字找回来。
        let chosen = chosen_item(completion).map(|item| (item.raw.label.clone(), item.raw.kind));
        let selected_id = chosen.and_then(|(label, kind)| {
            let is_chosen = |raw: &LspCompletionItem| raw.label == label && raw.kind == kind;
            let item = all_items.iter().find(|item| is_chosen(&item.raw))?;
            Some(item.raw.id)
        });
        completion.all_items = all_items;
        completion.filtered_prefix = None;
        filter_completion_items(completion, &at, selected_id);
        completion.request = Some(req);
        completion.pending_request = None;
        completion.is_incomplete = is_incomplete;
        completion.session_started_at = Some(Instant::now());

        DispatchResult {
            effects: Vec::from_iter(completion.resolve_selected()),
            state_changed: true,
        }
    }

    fn handle_completion_resolved(
        &mut self,
        id: u64,
        resolved: LspResolvedCompletion,
    ) -> DispatchResult {
        let completion = &mut self.state.ui.completion;
        let request = completion.request.as_ref();
        let tab = request.and_then(|request| request.tab(&self.state.editor));
        let idx = completion
            .all_items
            .iter()
            .position(|item| item.raw.id == id);
        let (Some(tab), Some(idx)) = (tab, idx) else {
            return DispatchResult::changed(false);
        };
        let mut raw = completion.all_items[idx].raw.clone();
        raw.apply_resolved(resolved);
        completion.all_items[idx] = CompletionItem::new(raw, &CodeContext::at_cursor(tab), false);
        DispatchResult::changed(completion.visible_indices.contains(&idx))
    }

    fn handle_signature_help(&mut self, payload: LspSignatureHelpPayload) -> DispatchResult {
        let popup = &mut self.state.ui.signature_help;
        let Some(request) = &popup.request else {
            return DispatchResult::changed(false);
        };
        let tab = request.tab(&self.state.editor);
        match tab.and_then(|_| signature_text(&payload)) {
            Some(text) => DispatchResult::changed(update(&mut popup.text, Some(text))),
            None => DispatchResult::changed(popup.close()),
        }
    }

    /// 等着的答案作废了；光标处还用得着就按现在的内容重新问，用不着就不等了。
    fn ask_again(&mut self, command: Command) -> DispatchResult {
        let ui = &mut self.state.ui;
        let is_completion = matches!(command, Command::LspCompletion);
        let request = match is_completion {
            true => &ui.completion.pending_request,
            false => &ui.signature_help.request,
        };
        let Some(request) = request else {
            return DispatchResult::changed(false);
        };
        let is_wanted = request.tab(&self.state.editor).is_some_and(|tab| {
            let at = CodeContext::at_cursor(tab);
            match is_completion {
                true => {
                    request.version == tab.edit_version
                        || rules_for(tab.language()).completes_at(&at)
                }
                false => is_in_call(&at),
            }
        });
        match (is_wanted, is_completion) {
            (true, _) => self.reduce_lsp_command(command),
            (false, true) => DispatchResult::changed(ui.completion.close()),
            (false, false) => DispatchResult::changed(ui.signature_help.close()),
        }
    }

    /// 刚打开的文件可能早就有诊断（例如工程检查的结果），立刻标出来。
    pub(in crate::kernel::store) fn show_known_problems(&mut self, path: &Path) {
        // 已有标记的标签页不动：那些位置跟着编辑走，比列表里的新。
        let unmarked =
            self.state.editor.pane.tabs.iter().any(|tab| {
                tab.path.as_deref() == Some(path) && tab.diagnostics().items().is_empty()
            });
        if unmarked && !self.state.problems.for_path(path).is_empty() {
            self.mark_tabs_with_problems(path);
        }
    }

    fn mark_tabs_with_problems(&mut self, path: &Path) -> bool {
        let is_open = self
            .state
            .editor
            .pane
            .tabs
            .iter()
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
            .pane
            .tabs
            .iter_mut()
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
        let target = self.state.active_tab().and_then(|tab| {
            let cursor = tab.buffer.pos_to_char(tab.buffer.cursor());
            let problem = tab.diagnostics().next_from(cursor, forward)?;
            Some(tab.buffer.rope().char_to_byte(problem.start))
        });
        match (self.active_path(), target) {
            (Some(path), Some(offset)) => {
                self.jump_to(path, Some(EditorTarget::ByteOffset(offset)))
            }
            _ => DispatchResult::changed(false),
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
            Action::LspHover {
                session,
                section,
                blocks,
            } => {
                let text = hover_text(&blocks);
                let docs = blocks.into_iter();
                let docs = docs.filter(|block| !matches!(block, LspHoverBlock::Code { .. }));
                let docs = hover_text(&docs.collect::<Vec<_>>());
                self.update_hover(session, |hover| match section {
                    HoverSection::Description => {
                        hover.description = text;
                        hover.docs = docs;
                    }
                    HoverSection::Definition => hover.definition = text,
                    HoverSection::Implementation => hover.implementation = text,
                })
            }
            Action::LspHoverCard {
                session,
                path,
                card,
                questions,
            } => {
                let awaits_usages = questions.usages;
                let mut result = self.update_hover(session, |hover| {
                    hover.card = Some(card);
                    hover.awaits_usages = awaits_usages;
                });
                if self.state.ui.hover.session == session {
                    result.effects.push(Effect::LspHoverDetailsRequest {
                        path,
                        session,
                        questions,
                    });
                }
                result
            }
            Action::LspHoverTypes {
                session,
                order,
                notes,
            } => self.update_hover(session, |hover| {
                hover.types.insert(order, notes);
            }),
            Action::LspHoverUsages { session, usages } => self.update_hover(session, |hover| {
                hover.usages = Some(usages);
                hover.awaits_usages = false;
            }),
            Action::LspDefinition { path, line, column } => {
                // 等了很久才答，用户已经去看别处了，就不要再跳。
                let is_unwanted = self.state.awaited_question().is_none();
                if self.state.lsp.waiting.take().is_some() && is_unwanted {
                    return DispatchResult::changed(true);
                }
                self.jump_to(path, Some(EditorTarget::Lsp { line, column }))
            }
            // 列表是提问时打开的。等答复时用户可能已经关掉它，不要再弹出来。
            Action::LspReferences { mut items } => {
                self.state.lsp.waiting = None;
                items.sort();
                items.dedup();
                DispatchResult::changed(self.state.locations.set_items(items))
            }
            Action::LspCodeActions { items } => {
                DispatchResult::changed(self.state.code_actions.set_items(items))
            }
            Action::LspWorkspaceSymbols { items } => {
                // 等答复的时候又去看别的列表了，就不要了。
                if !self.state.symbols_are_global || items.is_empty() {
                    return DispatchResult::changed(false);
                }
                self.state.symbols.edit_items(|found| found.extend(items));
                DispatchResult::changed(true)
            }
            Action::LspSymbols { .. } if self.state.symbols_are_global => {
                DispatchResult::changed(false)
            }
            Action::LspSymbols { items } => {
                DispatchResult::changed(self.state.symbols.set_items(items))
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
            Action::LspCompletionResolved { id, resolved } => {
                self.handle_completion_resolved(id, *resolved)
            }
            Action::LspSignatureHelp { payload } => self.handle_signature_help(payload),
            Action::LspAnswerOutdated { command } => self.ask_again(command),
            Action::LspNotReadyToAnswer { command } => self.keep_waiting(command),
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
