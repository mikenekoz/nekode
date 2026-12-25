use super::state::OpenText;
use super::Workbench;
use crate::kernel::lsp_status::LspProgressUpdate;
use crate::kernel::services::adapters::{text_on_disk, FileWatchEvent};
use crate::kernel::{Action as KernelAction, EditorAction};
use ropey::Rope;
use std::path::Path;
use std::time::Instant;

impl Workbench {
    /// 定时检查是否需要刷盘（由主循环调用）
    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        changed |= self.poll_file_watcher();
        changed |= self.poll_background();
        changed |= self.poll_settings();
        changed |= self.store.tick();
        self.poll_lsp_refresh();
        changed |= self.poll_stalled_hover();
        changed |= self.poll_idle_hover();
        self.with_lsp(|lsp| lsp.give_up_slow_usages());
        changed |= self.poll_definition_jump_highlight();
        changed |= self.poll_outline();
        self.track_recent_file();
        self.git.follow(self.store.state().editor.pane.tabs.iter());
        self.poll_completion_rank_save();
        self.poll_review();
        self.find_old_code();
        if self.noted_files.is_due() {
            changed |= self.read_noted_files();
        }

        changed
    }

    fn poll_file_watcher(&mut self) -> bool {
        let Some(watcher) = self.file_watcher.as_mut() else {
            return false;
        };
        let events = watcher.drain_events();
        if events.is_empty() {
            return false;
        }
        let mut changed = false;
        for event in events {
            match event {
                FileWatchEvent::EditorModified(path) => {
                    changed |= self.dispatch_editor(EditorAction::FileExternallyModified { path });
                }
                FileWatchEvent::EditorRemoved(path) => {
                    changed |= self.dispatch_editor(EditorAction::FileExternallyDeleted { path });
                }
                FileWatchEvent::WorkspaceCreated { path, is_dir } => {
                    changed |=
                        self.dispatch_kernel(KernelAction::ExplorerPathCreated { path, is_dir });
                }
                FileWatchEvent::WorkspaceDeleted { path } => {
                    changed |= self.dispatch_kernel(KernelAction::ExplorerPathDeleted { path });
                }
                FileWatchEvent::WorkspaceRenamed { from, to } => {
                    changed |= self.dispatch_kernel(KernelAction::ExplorerPathRenamed { from, to });
                }
                FileWatchEvent::WorkspaceDirChanged { path } => {
                    changed |= self.dispatch_kernel(KernelAction::ExplorerDirChanged { path });
                }
                FileWatchEvent::OnDisk(changes) => {
                    self.with_lsp(|lsp| lsp.files_changed(&changes));
                }
            }
        }
        changed
    }

    fn poll_global_search(&mut self) -> bool {
        let messages = self.global_search.iter().flat_map(|task| task.results());
        let messages: Vec<_> = messages.collect();
        let changed = !messages.is_empty();
        for message in messages {
            self.dispatch_kernel(KernelAction::SearchMessage(message));
        }
        changed
    }

    fn poll_file_listing(&mut self) -> bool {
        let listed = self.file_listing.as_ref();
        let Some(files) = listed.and_then(|task| task.results().last()) else {
            return false;
        };
        self.file_listing = None;
        self.dispatch_kernel(KernelAction::FilesListed(files))
    }

    /// 后台有结果送到，主循环被叫醒时调用。
    pub fn poll_background(&mut self) -> bool {
        self.poll_kernel_bus()
            | self.poll_global_search()
            | self.poll_file_listing()
            | self.minimap.poll()
            | self.pictures.poll()
            | self.formulas.poll()
            | self.mascot.poll()
            | self.poll_git()
            | self.poll_reviewed_files()
            | self.poll_commit()
    }

    /// 改动读好了。看改动的时候多半要跳转，语言服务器现在就启动，不等打开文件。
    fn poll_reviewed_files(&mut self) -> bool {
        let changed = self.review.poll();
        let files = self.review.files_to_prepare();
        self.prepare_lsp(files);
        changed
    }

    /// 有批注但没打开的文件，看看磁盘上变了没有。返回画面要不要更新。
    pub(super) fn read_noted_files(&mut self) -> bool {
        let state = self.store.state();
        let followed = state.notes.followed();
        let closed = followed.filter(|path| {
            // 原来的窗口里改了还没保存的，等回去了再看，磁盘上的不是最新的。
            state.editor.find_tab(path).is_none() && !self.commit.unsaved_behind.contains(*path)
        });
        let closed = closed.map(Path::to_path_buf).collect();
        let mut changed = false;
        for path in self.noted_files.changed(closed) {
            // 文件没了就当是空的，批注都标成已改动。
            let text = text_on_disk(&path).unwrap_or_default();
            changed |= self.store.follow_note_file(&path, &Rope::from_str(&text));
        }
        changed
    }

    /// 审阅开着时，隔一会儿看看又有哪些文件改过。
    pub(super) fn poll_review(&mut self) {
        if !self.review.wants_refresh() || self.review.read_commit() {
            return;
        }
        let Some(repo) = self.git.repo().cloned() else {
            return;
        };
        let state = self.store.state();
        let tabs = state.editor.pane.tabs.iter();
        let open = tabs.filter_map(|tab| {
            Some(OpenText {
                path: tab.path.clone()?,
                tab: tab.id,
                version: tab.edit_version,
                text: tab.buffer.rope().clone(),
                is_unsaved: tab.dirty,
            })
        });
        let (workspace, open) = (state.workspace_root.clone(), open.collect());
        self.review.refresh(repo, workspace, open);
    }

    fn poll_git(&mut self) -> bool {
        let texts = self.git.poll();
        let changed = !texts.is_empty();
        for (tab_id, text) in texts {
            self.dispatch_editor(EditorAction::SetCommittedText { tab_id, text });
        }
        changed
    }

    fn poll_kernel_bus(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..super::MAX_KERNEL_BUS_DRAIN_PER_TICK {
            let Some(action) = self.kernel_services.next_action() else {
                break;
            };
            let is_progress_end = matches!(
                &action,
                KernelAction::LspProgress {
                    update: LspProgressUpdate::End,
                    ..
                }
            );
            changed |= self.dispatch_kernel(action);
            if is_progress_end {
                self.lsp_sync.debounce.inlay_hints = Some(Instant::now());
                self.lsp_sync.debounce.folding_range = Some(Instant::now());
            }
        }
        changed
    }

    /// 停止输入后再重新提取大纲，不占用按键路径。
    fn poll_outline(&mut self) -> bool {
        if self.last_input_at.elapsed() < super::OUTLINE_IDLE_DELAY {
            return false;
        }
        let tab = self.store.state().active_tab();
        self.outline.is_stale(tab) && self.outline.refresh(tab)
    }

    fn track_recent_file(&mut self) {
        if let Some(path) = self
            .store
            .state()
            .active_tab()
            .and_then(|tab| tab.path.as_deref())
        {
            self.recent_files.record(path);
        }
    }

    fn poll_definition_jump_highlight(&mut self) -> bool {
        if self
            .pending_definition_highlight
            .as_ref()
            .is_some_and(|pending| {
                pending.armed_at.elapsed() >= super::DEFINITION_JUMP_PENDING_TIMEOUT
            })
        {
            self.pending_definition_highlight = None;
        }

        let Some(highlight) = self.definition_jump_highlight else {
            return false;
        };
        if highlight.started_at.elapsed() >= super::DEFINITION_JUMP_HIGHLIGHT_DURATION {
            self.definition_jump_highlight = None;
            return true;
        }

        false
    }

    fn poll_completion_rank_save(&mut self) {
        let is_due = self
            .pending_completion_rank_save_deadline
            .is_some_and(|deadline| deadline <= Instant::now());
        if is_due {
            self.flush_completion_rank_save();
        }
    }
}
