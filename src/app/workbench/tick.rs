use super::settings_parse::{parse_settings, ParsedSettings};
use super::{SearchJob, Workbench};
use crate::kernel::lsp_status::LspProgressUpdate;
use crate::kernel::services::adapters::{FileWatchEvent, KeybindingService, LspService};
use crate::kernel::services::ports::{GlobalSearchMessage, SearchMessage};
use crate::kernel::services::KernelMessagePayload;
use crate::kernel::{Action as KernelAction, EditorAction};
use std::time::Instant;

impl Workbench {
    /// 定时检查是否需要刷盘（由主循环调用）
    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        changed |= self.poll_file_watcher();
        changed |= self.poll_editor_search();
        changed |= self.poll_global_search();
        changed |= self.poll_kernel_bus();
        changed |= self.poll_settings();
        changed |= self.store.tick();
        self.poll_lsp_refresh();
        changed |= self.poll_idle_hover();
        changed |= self.poll_definition_jump_highlight();
        changed |= self.poll_outline();
        changed |= self.minimap.poll();
        changed |= self.pictures.poll();
        self.track_recent_file();
        self.poll_completion_rank_save();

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
            }
        }
        changed
    }

    fn poll_editor_search(&mut self) -> bool {
        let pane = self.active_editor_pane();
        let messages = SearchJob::drain(
            &mut self.editor_search,
            super::MAX_EDITOR_SEARCH_DRAIN_PER_TICK,
            SearchMessage::ends_search,
        );
        let mut changed = false;
        for message in messages {
            changed |= self.dispatch_editor(EditorAction::SearchMessage { pane, message });
        }
        changed
    }

    fn poll_global_search(&mut self) -> bool {
        let messages = SearchJob::drain(
            &mut self.global_search,
            super::MAX_GLOBAL_SEARCH_DRAIN_PER_TICK,
            GlobalSearchMessage::ends_search,
        );
        let mut changed = false;
        for message in messages {
            changed |= self.dispatch_kernel(KernelAction::SearchMessage(message));
        }
        changed
    }

    /// 后台有结果送到，主循环被叫醒时调用。
    pub fn poll_background(&mut self) -> bool {
        self.poll_kernel_bus() | self.minimap.poll() | self.pictures.poll()
    }

    fn poll_kernel_bus(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..super::MAX_KERNEL_BUS_DRAIN_PER_TICK {
            let Ok(message) = self.kernel_services.try_recv() else {
                break;
            };
            let queue_wait = message.enqueued_at.elapsed();
            if queue_wait.as_millis() > 1 {
                tracing::debug!(
                    queue_wait_ms = queue_wait.as_millis() as u64,
                    target = "lsp.pipeline",
                    "kernel bus queue wait"
                );
            }
            let KernelMessagePayload::Action(action) = message.payload;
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

    fn poll_settings(&mut self) -> bool {
        if !super::settings_enabled() {
            return false;
        }

        let Some(path) = self.settings_path.as_ref() else {
            return false;
        };

        if self.last_settings_check.elapsed() < super::SETTINGS_CHECK_INTERVAL {
            return false;
        }
        self.last_settings_check = Instant::now();

        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if modified.is_some() && modified != self.last_settings_modified {
            self.last_settings_modified = modified;
            return self.reload_settings();
        }

        false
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

    pub(super) fn reload_settings(&mut self) -> bool {
        if !super::settings_enabled() {
            return false;
        }

        let settings = match crate::kernel::services::adapters::settings::load_settings() {
            Ok(settings) => settings,
            Err(error) => {
                self.notify(error);
                return true;
            }
        };

        let ParsedSettings {
            keybindings,
            editor_config,
            lsp_settings_override,
            lsp_server_overrides,
            outline_visible,
        } = parse_settings(settings);

        let _ = self
            .store
            .dispatch(KernelAction::SetOutlineVisible(outline_visible));

        let _ = self.store.dispatch(KernelAction::EditorConfigUpdated {
            config: editor_config.clone(),
        });

        if let Some(service) = self.kernel_services.get_mut::<KeybindingService>() {
            *service = keybindings;
        } else {
            let _ = self.kernel_services.register(keybindings);
        }
        if let Some(service) = self.kernel_services.get_mut::<LspService>() {
            let mut global_override = None;
            if super::lsp_command_override().is_none() {
                global_override = lsp_settings_override;
            }

            if service.reconfigure(global_override, lsp_server_overrides) {
                self.lsp_sync.open_paths.clear();
                self.lsp_sync.open_paths_version = 0;
            }
        }

        self.last_settings_modified = self
            .settings_path
            .as_ref()
            .and_then(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok());

        true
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
