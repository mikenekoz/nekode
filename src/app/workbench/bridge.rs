use super::Workbench;
use crate::core::event::KeyCode;
use crate::core::{perf, Command};
use crate::kernel::services::adapters::{
    free_copy_name, is_same_entry, ClipboardService, Expected,
};
use crate::kernel::state::{ConfirmDialog, DialogChoice, PendingAction};
use crate::kernel::{Action as KernelAction, EditorAction, Effect as KernelEffect};
use std::path::{Path, PathBuf};
use std::time::Instant;

impl Workbench {
    pub(super) fn dispatch_kernel(&mut self, action: KernelAction) -> bool {
        if let KernelAction::LspDefinition { path, line, .. } = &action {
            self.pending_definition_highlight = Some(super::PendingDefinitionHighlight {
                path: path.clone(),
                row: *line as usize,
                armed_at: Instant::now(),
            });
        }

        let _scope = perf::scope("kernel.dispatch");
        let result = {
            let _scope = perf::scope("kernel.reduce");
            self.store.dispatch(action)
        };
        self.store.follow_notes();
        self.forget_closed_markdown();
        self.sync_lsp();
        self.sync_file_watcher();
        {
            let _scope = perf::scope("kernel.effects");
            for effect in result.effects {
                self.run_effect(effect);
            }
        }
        let highlighted = self.try_activate_definition_jump_highlight();
        result.state_changed || highlighted
    }

    pub(super) fn run_command(&mut self, command: Command) -> bool {
        // 汇总里的行号和有没有改动要是最新的。
        if matches!(command, Command::ShowNotes | Command::CopyNotes) {
            self.read_noted_files();
        }
        self.dispatch_kernel(KernelAction::RunCommand(command))
    }

    pub(super) fn dispatch_editor(&mut self, action: EditorAction) -> bool {
        self.dispatch_kernel(KernelAction::Editor(action))
    }

    /// 光标到了刚跳转的那一行，就把它标出来。
    fn try_activate_definition_jump_highlight(&mut self) -> bool {
        let Some(pending) = self
            .pending_definition_highlight
            .take_if(|pending| pending.armed_at.elapsed() < super::DEFINITION_JUMP_PENDING_TIMEOUT)
        else {
            self.pending_definition_highlight = None;
            return false;
        };
        let landed = self.store.state().active_tab().filter(|tab| {
            tab.path.as_ref() == Some(&pending.path) && tab.buffer.cursor().0 == pending.row
        });
        let Some(tab) = landed else {
            self.pending_definition_highlight = Some(pending);
            return false;
        };
        self.definition_jump_highlight = Some(super::DefinitionJumpHighlight {
            tab_id: tab.id,
            row: pending.row,
            started_at: Instant::now(),
        });
        true
    }

    /// 移动或复制文件。目标已存在时先问要不要覆盖。
    fn transfer_path(&mut self, from: PathBuf, to: PathBuf, overwrite: bool, copy: bool) {
        if !self.is_workspace_entry(&from) || !self.is_workspace_entry(&to) {
            return;
        }
        let to = match copy && from == to {
            true => free_copy_name(&from),
            false => to,
        };
        let state = self.store.state();
        if let Some(path) = state.unsaved_in_the_way(&from, &to).filter(|_| !copy) {
            let label = state.relative_label(path);
            self.notify(format!(
                "{label} has unsaved changes, save or close it first"
            ));
            return;
        }
        let existing = std::fs::symlink_metadata(&to).ok();
        let asks = |_: &std::fs::Metadata| !overwrite && !is_same_entry(&from, &to);
        if let Some(existing) = existing.filter(asks) {
            let label = self.store.state().relative_label(&to);
            let message = if existing.is_dir() {
                format!("Overwrite folder \"{label}\" and all contents?")
            } else {
                format!("Overwrite file \"{label}\"?")
            };
            let action = if copy {
                PendingAction::CopyPath {
                    from,
                    to,
                    overwrite: true,
                }
            } else {
                PendingAction::RenamePath {
                    from,
                    to,
                    overwrite: true,
                }
            };
            let choices = vec![DialogChoice {
                key: KeyCode::Enter,
                label: "Overwrite",
                action,
            }];
            let dialog = ConfirmDialog { message, choices };
            self.dispatch_kernel(KernelAction::ShowConfirmDialog(dialog));
        } else if copy {
            self.runtime.copy_path(from, to, overwrite);
        } else {
            self.runtime.rename_path(from, to, overwrite);
        }
    }

    /// 改动磁盘之前的最后一道检查：只碰工作区里面的东西。
    fn is_workspace_entry(&self, path: &Path) -> bool {
        let inside = self.store.state().is_workspace_entry(path);
        if !inside {
            self.push_log_line(&format!(
                "[fs] rejected out-of-workspace path: {}",
                path.display()
            ));
        }
        inside
    }

    fn run_effect(&mut self, effect: KernelEffect) {
        if let Some(reason) = self
            .commit
            .why_no_code()
            .filter(|_| needs_all_code(&effect))
        {
            self.notify(reason);
            return;
        }
        match effect {
            KernelEffect::LoadFile(path) => self.open_file(path),
            KernelEffect::EditFile(path) => self.edit_file(path),
            KernelEffect::SaveCopy {
                path,
                rope,
                overwrite,
            } => self.runtime.save_copy(path, rope, overwrite),
            KernelEffect::ListFolder { typed, path } => self.runtime.list_folder(typed, path),
            KernelEffect::LoadDir(path) => self.runtime.load_dir(path),
            KernelEffect::ReloadFile(request) => self.runtime.reload_file(request),
            KernelEffect::CreateFile(path) => self.runtime.create_file(path),
            KernelEffect::CreateDir(path) => self.runtime.create_dir(path),
            KernelEffect::RenamePath {
                from,
                to,
                overwrite,
            } => self.transfer_path(from, to, overwrite, false),
            KernelEffect::CopyPath {
                from,
                to,
                overwrite,
            } => self.transfer_path(from, to, overwrite, true),
            KernelEffect::DeletePath { path } => {
                if self.is_workspace_entry(&path) {
                    self.runtime.delete_path(path);
                }
            }
            KernelEffect::WriteFile {
                path,
                rope,
                revision,
                overwrite,
            } => {
                let mut expected = Expected::Anything;
                if let Some(watcher) = self.file_watcher.as_mut() {
                    if !overwrite {
                        expected = watcher.expected(&path);
                    }
                    watcher.begin_write(&path);
                }
                self.runtime.write_file(path, revision, rope, expected);
            }
            KernelEffect::ApplyFileEdits {
                position_encoding,
                resource_ops,
                edits,
            } => self
                .runtime
                .apply_file_edits(position_encoding, resource_ops, edits),
            KernelEffect::ParseSyntax { tab_id, job } => self.runtime.parse_syntax(tab_id, job),

            KernelEffect::ReloadSettings => {
                self.reload_settings();
                self.palette_refresh_requested = true;
            }
            KernelEffect::OpenSettings => self.open_settings(),
            KernelEffect::ReviewChanges => self.open_review(),
            KernelEffect::CloseReview => self.review.close(),
            KernelEffect::ShowOldCode { path, row } => self.show_old_code(path, row),
            KernelEffect::ReviewCommit { name, then } => self.review_commit(name, then),
            KernelEffect::ReturnToWorkspace(there) => self.leave_commit_for(there),
            KernelEffect::Restart { root } => {
                if !self.reopen_commit() {
                    self.pending_restart = Some(root);
                }
            }

            KernelEffect::ListFiles { root } => {
                let recent = self.recent_labels();
                self.dispatch_kernel(KernelAction::RecentFiles(recent));
                self.file_listing = Some(self.runtime.list_files(root));
            }
            KernelEffect::StartGlobalSearch { root, matcher } => {
                self.global_search = Some(self.runtime.search_workspace(root, matcher));
            }
            KernelEffect::CancelGlobalSearch => self.global_search = None,

            KernelEffect::SetClipboardText(text) => self.set_clipboard_text(&text),
            KernelEffect::RequestClipboardText { put } => {
                let text = self
                    .kernel_services
                    .get_mut::<ClipboardService>()
                    .map(|service| service.get_text());
                match text {
                    Some(Ok(text)) if !text.is_empty() => {
                        self.dispatch_editor(match put {
                            Some(put) => EditorAction::PutText { text, put },
                            None => EditorAction::InsertText { text },
                        });
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        self.maybe_warn_clipboard_unavailable();
                        self.push_log_line(&format!("[clipboard] {err}"));
                    }
                    None => self.maybe_warn_clipboard_unavailable(),
                }
            }

            KernelEffect::LspHoverRequest { path, position } => self.request_hover(&path, position),
            KernelEffect::LspHoverDetailsRequest {
                path,
                session,
                questions,
            } => self.with_lsp_client(&path, |lsp| lsp.request_hover_details(session, questions)),
            KernelEffect::LspDefinitionRequest { path, position } => {
                self.with_lsp_client(&path, |lsp| lsp.request_definition(&path, position))
            }
            KernelEffect::LspReferencesRequest { path, position } => {
                self.with_lsp_client(&path, |lsp| lsp.request_references(&path, position))
            }
            KernelEffect::LspCodeActionRequest { path, position } => {
                self.with_lsp_client(&path, |lsp| lsp.request_code_action(&path, position))
            }
            KernelEffect::LspCompletionRequest {
                path,
                position,
                trigger,
            } => self.with_lsp_client(&path, |lsp| {
                lsp.request_completion(&path, position, trigger)
            }),
            KernelEffect::LspCompletionResolveRequest { path, item } => {
                self.with_lsp_client(&path, |lsp| lsp.request_completion_resolve(&item))
            }
            KernelEffect::LspInlayHintsRequest {
                path,
                version,
                range,
            } => self.with_lsp_client(&path, |lsp| lsp.request_inlay_hints(&path, range, version)),
            KernelEffect::LspFoldingRangeRequest { path, version } => {
                self.with_lsp_client(&path, |lsp| lsp.request_folding_range(&path, version))
            }
            KernelEffect::LspSignatureHelpRequest { path, position } => {
                self.with_lsp_client(&path, |lsp| lsp.request_signature_help(&path, position))
            }
            KernelEffect::LspRenameRequest {
                path,
                position,
                new_name,
            } => self.with_lsp_client(&path, |lsp| lsp.request_rename(&path, position, new_name)),
            KernelEffect::LspFormatRequest { path, indent } => {
                self.with_lsp_client(&path, |lsp| lsp.request_format(&path, indent))
            }
            KernelEffect::LspRangeFormatRequest {
                path,
                range,
                indent,
            } => self.with_lsp_client(&path, |lsp| lsp.request_range_format(&path, range, indent)),
            KernelEffect::LspDocumentSymbolsRequest { path } => {
                self.with_lsp_client(&path, |lsp| lsp.request_document_symbols(&path))
            }
            KernelEffect::LspWorkspaceSymbolsRequest { query, unable } => {
                self.with_lsp(|lsp| lsp.request_workspace_symbols(&query, &unable))
            }
            KernelEffect::LspExecuteCommand { path, command } => {
                self.with_lsp_client(&path, |lsp| lsp.execute_command(command))
            }
            KernelEffect::LspShutdown => self.with_lsp(|lsp| lsp.shutdown()),
        }
    }

    fn sync_file_watcher(&mut self) {
        let Some(watcher) = self.file_watcher.as_mut() else {
            return;
        };
        let editor = &self.store.state().editor;
        if editor.open_paths_version == self.lsp_sync.file_watcher_open_paths_version {
            return;
        }
        watcher.sync_open_files(
            editor
                .pane
                .tabs
                .iter()
                .filter_map(|tab| tab.path.as_deref()),
        );
        self.lsp_sync.file_watcher_open_paths_version = editor.open_paths_version;
    }
}

/// 用户自己要做的事里，要有全部代码才做得了的。
fn needs_all_code(effect: &KernelEffect) -> bool {
    matches!(
        effect,
        KernelEffect::ListFiles { .. }
            | KernelEffect::StartGlobalSearch { .. }
            | KernelEffect::LspDefinitionRequest { .. }
            | KernelEffect::LspReferencesRequest { .. }
            | KernelEffect::LspDocumentSymbolsRequest { .. }
            | KernelEffect::LspWorkspaceSymbolsRequest { .. }
    )
}
