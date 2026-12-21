//! 工作台模块：统一管理视图和输入分发

use crate::core::event::InputEvent;
use crate::core::wakeup::WakeupSender;
use crate::core::Command;
use crate::core::{env, perf};
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::lsp_status::LspServerStatus;
use crate::kernel::services::adapters::lsp::LspServerCommandOverride;
use crate::kernel::services::adapters::{AppMessage, AsyncRuntime, RecentFiles};
use crate::kernel::services::adapters::{
    ClipboardService, FileWatcherService, GlobalSearchService, KeybindingService, LspService,
    SearchService, SearchTask,
};
use crate::kernel::services::ports::{
    EditorConfig, GlobalSearchMessage, LspServerKind, SearchMessage,
};
use crate::kernel::services::KernelServiceHost;
use crate::kernel::{Action as KernelAction, EditorAction, Store};
use crate::models::build_file_tree;
use crate::tui::window::Progress;
use crate::ui::backend::Backend;
use crate::ui::core::color_support::{detect_terminal_color_support, TerminalColors};
use crate::ui::core::geom::Rect;
use crate::views::markdown::MarkdownDocument;
use crate::views::{ExplorerView, TabRow};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

mod bridge;
mod dnd_rules;
mod input;
mod interaction;
mod lsp;
mod mouse;
mod mouse_tracker;
mod render;
mod settings_parse;
mod state;
#[cfg(test)]
#[path = "../../../tests/unit/app/workbench.rs"]
mod tests;
mod tick;
mod util;

use state::{
    is_picture, FrameLayout, InteractionState, LspSyncState, MinimapState, OutlineState,
    PictureState, PreviewState, RenderCache, ThemeState, UiDisplayState,
};

const STATUS_HEIGHT: u16 = 1;
const SIDEBAR_WIDTH_PERCENT: u16 = 20;
const SIDEBAR_MIN_WIDTH: u16 = 20;
const MAX_EDITOR_SEARCH_DRAIN_PER_TICK: usize = 256;
const MAX_GLOBAL_SEARCH_DRAIN_PER_TICK: usize = 256;
const MAX_KERNEL_BUS_DRAIN_PER_TICK: usize = 256;
const EDITOR_SEARCH_CHANNEL_CAP: usize = 64;
const GLOBAL_SEARCH_CHANNEL_CAP: usize = 64;
const SETTINGS_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const OUTLINE_IDLE_DELAY: Duration = Duration::from_millis(200);
const HOVER_IDLE_DELAY: Duration = Duration::from_millis(500);
const DEFINITION_JUMP_HIGHLIGHT_DURATION: Duration = Duration::from_millis(1100);
const DEFINITION_JUMP_PENDING_TIMEOUT: Duration = Duration::from_secs(10);

/// 一次输入处理完之后，主循环该做什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventResult {
    Consumed,
    Ignored,
    Quit,
    /// 用新的工作区根目录重建工作台。
    Restart(PathBuf),
}

#[derive(Debug, Clone)]
struct PendingDefinitionHighlight {
    path: PathBuf,
    row: usize,
    armed_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct DefinitionJumpHighlight {
    tab_id: TabId,
    row: usize,
    started_at: Instant,
}

fn settings_enabled() -> bool {
    !cfg!(test) && !env::flag("ZCODE_DISABLE_SETTINGS")
}

fn lsp_enabled() -> bool {
    if env::flag("ZCODE_DISABLE_LSP") {
        return false;
    }

    if cfg!(test) {
        return std::env::var("ZCODE_LSP_COMMAND")
            .ok()
            .as_deref()
            .map(str::trim)
            .is_some_and(|v| !v.is_empty());
    }

    true
}

fn lsp_command_override() -> Option<(String, Vec<String>)> {
    let command = std::env::var("ZCODE_LSP_COMMAND")
        .ok()
        .map(|s| s.trim().to_string())?;
    if command.is_empty() {
        return None;
    }
    let args = std::env::var("ZCODE_LSP_ARGS")
        .ok()
        .unwrap_or_default()
        .split_whitespace()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    Some((command, args))
}

/// 正在后台跑的一次搜索。
struct SearchJob<Message> {
    /// 丢弃时取消搜索。
    _task: SearchTask,
    messages: Receiver<Message>,
}

impl<Message> SearchJob<Message> {
    /// 取出已经到了的消息，最多 `limit` 条；搜索结束后把 `job` 清空。
    fn drain(
        job: &mut Option<Self>,
        limit: usize,
        ends_search: impl Fn(&Message) -> bool,
    ) -> Vec<Message> {
        let mut drained = Vec::new();
        let Some(running) = job else {
            return drained;
        };
        while drained.len() < limit {
            match running.messages.try_recv() {
                Ok(message) => {
                    let ended = ends_search(&message);
                    drained.push(message);
                    if ended {
                        *job = None;
                        break;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    *job = None;
                    break;
                }
            }
        }
        drained
    }
}

pub struct Workbench {
    store: Store,
    explorer: ExplorerView,
    editor_search: Option<SearchJob<SearchMessage>>,
    clipboard_unavailable_warned: bool,
    settings_path: Option<PathBuf>,
    last_settings_check: Instant,
    last_settings_modified: Option<SystemTime>,
    last_input_at: Instant,
    ui: UiDisplayState,
    lsp_sync: LspSyncState,
    theme: ThemeState,
    ui_runtime: crate::ui::core::runtime::UiRuntime,
    ui_tree: crate::ui::core::tree::UiTree,
    runtime: AsyncRuntime,
    kernel_services: KernelServiceHost,
    global_search: Option<SearchJob<GlobalSearchMessage>>,
    frame_layout: FrameLayout,
    render_cache: RenderCache,
    interaction: InteractionState,
    pending_definition_highlight: Option<PendingDefinitionHighlight>,
    definition_jump_highlight: Option<DefinitionJumpHighlight>,
    pending_restart: Option<PathBuf>,
    /// 用户要求重新读取终端配色；只有主循环能安全地询问终端。
    palette_refresh_requested: bool,
    pending_completion_rank_save_deadline: Option<Instant>,
    file_watcher: Option<FileWatcherService>,
    tab_row: TabRow,
    outline: OutlineState,
    minimap: MinimapState,
    pictures: PictureState,
    preview: PreviewState,
    recent_files: RecentFiles,
}

impl Workbench {
    pub fn new(
        root_path: &Path,
        runtime: AsyncRuntime,
        wakeup: Option<WakeupSender>,
    ) -> std::io::Result<Self> {
        let file_tree = build_file_tree(root_path)?;
        let absolute_root = file_tree.absolute_root().to_path_buf();
        let mut keybindings = KeybindingService::new();
        let mut editor_config = EditorConfig::default();
        let mut lsp_settings_override: Option<(String, Vec<String>, Option<serde_json::Value>)> =
            None;
        let mut lsp_server_overrides: FxHashMap<LspServerKind, LspServerCommandOverride> =
            FxHashMap::default();
        let mut outline_visible = true;

        let settings_path = if !settings_enabled() {
            None
        } else {
            crate::kernel::services::adapters::ensure_settings_file()
                .ok()
                .or_else(crate::kernel::services::adapters::get_settings_path)
        };
        let last_settings_modified = settings_path
            .as_ref()
            .and_then(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok());

        let mut settings_error = None;
        if settings_enabled() {
            match crate::kernel::services::adapters::settings::load_settings() {
                Ok(settings) => {
                    let parsed = settings_parse::parse_settings(settings);
                    keybindings = parsed.keybindings;
                    editor_config = parsed.editor_config;
                    lsp_settings_override = parsed.lsp_settings_override;
                    lsp_server_overrides = parsed.lsp_server_overrides;
                    outline_visible = parsed.outline_visible;
                }
                Err(error) => settings_error = Some(error),
            }
        }

        let terminal_colors = TerminalColors {
            support: detect_terminal_color_support(),
            palette: Default::default(),
        };

        let minimap = MinimapState::new(runtime.tokio_handle(), wakeup.clone());
        let pictures = PictureState::new(runtime.tokio_handle(), wakeup.clone());
        let mut kernel_services = KernelServiceHost::new();
        if let Some(wakeup) = wakeup {
            kernel_services.set_wakeup(wakeup);
        }
        let _ = kernel_services.register(ClipboardService::new());
        let _ = kernel_services.register(SearchService::new(runtime.tokio_handle().clone()));
        let _ = kernel_services.register(GlobalSearchService::new(runtime.tokio_handle().clone()));
        let _ = kernel_services.register(keybindings);
        if lsp_enabled() {
            let ctx = kernel_services.context();
            let mut service = LspService::new(absolute_root.clone(), ctx);
            if let Some((command, args)) = lsp_command_override() {
                service = service.with_command(command, args);
            } else if let Some((command, args, initialization_options)) = lsp_settings_override {
                service =
                    service.with_command_and_init_options(command, args, initialization_options);
            } else if !lsp_server_overrides.is_empty() {
                service = service.with_server_command_overrides(lsp_server_overrides);
            }
            let _ = kernel_services.register(service);
        }

        let completion_ranker =
            crate::kernel::services::adapters::settings::load_completion_ranker();
        let watcher_root = absolute_root.clone();
        let recent_files = RecentFiles::load(
            absolute_root.clone(),
            settings_enabled()
                .then(RecentFiles::default_storage)
                .flatten(),
        );
        let mut store = Store::new(crate::kernel::AppState::new(
            absolute_root,
            file_tree,
            editor_config,
        ))
        .with_completion_ranker(completion_ranker);
        let _ = store.dispatch(KernelAction::SetOutlineVisible(outline_visible));
        let lsp_open_paths_version = store.state().editor.open_paths_version;
        let file_watcher_open_paths_version = store.state().editor.open_paths_version;

        let mut workbench = Self {
            store,
            explorer: ExplorerView::new(),
            editor_search: None,
            clipboard_unavailable_warned: false,
            settings_path,
            last_settings_check: Instant::now(),
            last_settings_modified,
            last_input_at: Instant::now(),
            ui: UiDisplayState::default(),
            lsp_sync: LspSyncState {
                open_paths_version: lsp_open_paths_version,
                file_watcher_open_paths_version,
                ..LspSyncState::default()
            },
            theme: ThemeState::new(terminal_colors),
            ui_runtime: crate::ui::core::runtime::UiRuntime::new(),
            ui_tree: crate::ui::core::tree::UiTree::new(),
            runtime,
            kernel_services,
            global_search: None,
            frame_layout: FrameLayout::default(),
            render_cache: RenderCache::default(),
            interaction: InteractionState::default(),
            pending_definition_highlight: None,
            definition_jump_highlight: None,
            pending_restart: None,
            palette_refresh_requested: false,
            pending_completion_rank_save_deadline: None,
            file_watcher: match FileWatcherService::new(watcher_root.as_path()) {
                Ok(w) => Some(w),
                Err(e) => {
                    tracing::warn!(error = %e, "File watcher unavailable");
                    None
                }
            },
            tab_row: TabRow::default(),
            outline: OutlineState::default(),
            minimap,
            pictures,
            preview: PreviewState::default(),
            recent_files,
        };

        workbench.maybe_warn_clipboard_unavailable();
        if let Some(error) = settings_error {
            workbench.notify(error);
        }
        Ok(workbench)
    }

    pub fn take_palette_refresh_request(&mut self) -> bool {
        std::mem::take(&mut self.palette_refresh_requested)
    }

    /// 用户要退出或重启时，返回主循环该做的事。
    pub fn take_exit(&mut self) -> Option<EventResult> {
        let exit = if self.store.state().ui.should_quit {
            EventResult::Quit
        } else {
            EventResult::Restart(self.pending_restart.take()?)
        };
        self.flush_completion_rank_save();
        Some(exit)
    }

    fn flush_completion_rank_save(&mut self) {
        self.pending_completion_rank_save_deadline = None;

        if !self.store.completion_ranker_is_dirty() {
            return;
        }

        if crate::kernel::services::adapters::settings::save_completion_ranker(
            self.store.completion_ranker(),
        ) {
            self.store.clear_completion_ranker_dirty();
        }
    }

    /// 打开文件：图片放进查看器，其余读进编辑器。
    pub fn open_file(&mut self, path: PathBuf) {
        if is_picture(&path) {
            self.pictures.view(path);
        } else {
            self.runtime.load_file(path);
        }
    }

    pub(super) fn open_settings(&mut self) {
        if !settings_enabled() {
            return;
        }

        let path = match crate::kernel::services::adapters::ensure_settings_file() {
            Ok(path) => path,
            Err(e) => {
                tracing::error!(error = %e, "ensure_settings_file failed");
                self.notify(format!("Could not open settings: {e}"));
                return;
            }
        };

        self.settings_path = Some(path.clone());
        self.last_settings_modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        self.runtime.load_file(path);
    }

    pub fn handle_message(&mut self, msg: AppMessage) {
        match msg {
            AppMessage::DirLoaded { path, entries } => {
                self.dispatch_kernel(KernelAction::DirLoaded { path, entries });
            }
            AppMessage::DirLoadError { path, error } => {
                tracing::warn!(path = %path.display(), error = %error, "load_dir failed");
                self.notify_failure("read", &path, &error);
                self.dispatch_kernel(KernelAction::DirLoadError { path });
            }
            AppMessage::FileLoaded { path, content } => {
                let pane = self
                    .store
                    .state()
                    .ui
                    .pending_editor_nav
                    .as_ref()
                    .filter(|p| p.path.as_path() == path.as_path())
                    .map(|p| p.pane)
                    .unwrap_or_else(|| self.active_editor_pane());
                self.dispatch_editor(EditorAction::OpenFile {
                    pane,
                    path,
                    content,
                });
                self.run_command(Command::FocusEditor);
            }
            AppMessage::FilesListed(files) => {
                let files = self.recent_first(files);
                self.dispatch_kernel(KernelAction::FilesListed(files));
            }
            AppMessage::FileSaved {
                pane,
                path,
                success,
                version,
                head,
            } => {
                let save_key = (pane, path.clone());
                if self
                    .lsp_sync
                    .file_save_versions
                    .get(&save_key)
                    .is_some_and(|last| *last > version)
                {
                    return;
                }
                self.lsp_sync.file_save_versions.insert(save_key, version);

                if success {
                    if let Some(watcher) = self.file_watcher.as_mut() {
                        watcher.acknowledge_write(path.as_path());
                    }

                    if let Some(service) = self.kernel_services.get_mut::<LspService>() {
                        service.save_document(&path);
                    }

                    if self
                        .settings_path
                        .as_ref()
                        .is_some_and(|settings_path| settings_path.as_path() == path.as_path())
                    {
                        self.reload_settings();
                    }
                }

                self.dispatch_editor(EditorAction::Saved {
                    pane,
                    path,
                    success,
                    head,
                });
            }
            AppMessage::FileError { path, error } => {
                tracing::error!(path = %path.display(), error = %error, "load_file failed");
                self.notify_failure("open", &path, &error);
            }
            AppMessage::PathCreated { path, is_dir } => {
                self.dispatch_kernel(KernelAction::ExplorerPathCreated { path, is_dir });
            }
            AppMessage::PathDeleted { path } => {
                self.dispatch_kernel(KernelAction::ExplorerPathDeleted { path });
            }
            AppMessage::PathRenamed { from, to } => {
                self.dispatch_kernel(KernelAction::ExplorerPathRenamed { from, to });
            }
            AppMessage::FsOpError {
                op,
                path,
                to,
                error,
            } => {
                tracing::warn!(op, path = %path.display(), ?to, error, "workbench.fs_op_failed");
                let verb = match op {
                    "write_file" => "save",
                    "create_file" | "create_dir" | "apply_create_file" => "create",
                    "rename_path" | "apply_rename_file" => "move",
                    "copy_path" => "copy",
                    "delete_path" | "apply_delete_file" => "delete",
                    _ => "edit",
                };
                self.notify_failure(verb, &path, &error);
            }
            AppMessage::FileReloaded { request, content } => {
                self.dispatch_editor(EditorAction::FileReloaded { content, request });
            }
            AppMessage::SyntaxHighlightsComputed {
                tab_id,
                version,
                patches,
            } => {
                self.dispatch_editor(EditorAction::ApplySyntaxHighlightPatches {
                    tab_id,
                    version,
                    patches,
                });
            }
        }
    }

    /// 最近打开的文件排到前面。正在看的那个排在它们最后，这样直接回车就是回到上一个文件。
    fn recent_first(&self, files: Vec<String>) -> Vec<String> {
        let mut recent: Vec<String> = self
            .recent_files
            .existing()
            .map(|file| file.to_string_lossy().into_owned())
            .collect();
        let active = self.active_editor_tab().and_then(|tab| tab.path.as_deref());
        let active = active.map(|path| self.store.state().relative_label(path));
        recent.sort_by_key(|file| active.as_ref() == Some(file));
        let others = files.into_iter().filter(|file| !recent.contains(file));
        let others: Vec<String> = others.collect();
        recent.extend(others);
        recent
    }

    /// 在状态栏上说明一次操作没有成功。
    fn notify_failure(&mut self, verb: &str, path: &Path, error: &str) {
        let label = self.store.state().relative_label(path);
        self.notify(format!("Could not {verb} {label}: {error}"));
    }

    fn notify(&mut self, text: String) {
        self.dispatch_kernel(KernelAction::ShowNotice(text));
    }

    #[cfg(feature = "perf")]
    pub fn bench_run_command(&mut self, command: Command) {
        self.run_command(command);
    }

    #[cfg(feature = "perf")]
    pub fn bench_open_file(&mut self, pane: usize, path: PathBuf, content: String) {
        self.dispatch_editor(EditorAction::OpenFile {
            pane,
            path,
            content,
        });
    }

    /// 按终端的实际色彩能力与背景色重新派生配色；`new` 只能根据环境变量猜。
    pub fn set_terminal_colors(&mut self, colors: TerminalColors) {
        self.theme = ThemeState::new(colors);
    }

    fn active_editor_tab(&self) -> Option<&EditorTabState> {
        self.store.state().active_tab()
    }

    /// 终端窗口的标题：当前文件与工作区名。
    pub fn window_title(&self) -> String {
        let root = &self.store.state().workspace_root;
        let workspace = root.file_name().unwrap_or(root.as_os_str());
        let workspace = workspace.to_string_lossy();
        match self.active_editor_tab() {
            Some(tab) => {
                let mark = if tab.dirty { "● " } else { "" };
                format!("{mark}{} — {workspace}", tab.title)
            }
            None => workspace.into_owned(),
        }
    }

    /// 语言服务器正在做的事的进度，例如建立索引。
    pub fn background_progress(&self) -> Option<Progress> {
        let servers = &self.store.state().lsp.server_status;
        let task = servers.values().find_map(LspServerStatus::current_task)?;
        Some(match task.percentage {
            Some(percent) => Progress::Percent(percent.min(100) as u8),
            None => Progress::Busy,
        })
    }

    /// 换标签页时立刻换大纲；同一文件的编辑由 tick 在停止输入后更新。
    fn sync_outline_tab(&mut self) {
        let tab = self.store.state().active_tab();
        if self.outline.is_other_tab(tab) {
            self.outline.refresh(tab);
        }
    }

    fn outline_shown(&self) -> bool {
        let ui = &self.store.state().ui;
        ui.sidebar_visible && ui.outline_visible
    }

    /// 命令当前绑定的按键，写成给人看的样子。
    fn key_label_for(&self, command: &Command) -> Option<String> {
        self.kernel_services
            .get::<KeybindingService>()?
            .key_for(command)
            .map(|key| key.to_string())
    }

    pub fn runtime(&self) -> &AsyncRuntime {
        &self.runtime
    }

    pub fn state(&self) -> &crate::kernel::AppState {
        self.store.state()
    }

    pub fn has_lsp_service(&self) -> bool {
        self.kernel_services.get::<LspService>().is_some()
    }

    fn active_editor_pane(&self) -> usize {
        self.store.state().ui.editor_layout.active_pane
    }

    /// 活动标签页是 Markdown 时，保证解析结果是最新的。
    fn refresh_active_markdown(&mut self) {
        let Some(tab) = self.store.state().active_tab().filter(|t| t.is_markdown()) else {
            return;
        };
        let docs = &mut self.render_cache.markdown_docs;
        if docs.get(&tab.id).map(MarkdownDocument::version) != Some(tab.edit_version) {
            let doc = MarkdownDocument::new(tab.buffer.rope(), tab.edit_version);
            docs.insert(tab.id, doc);
        }
    }

    /// 活动标签页的 Markdown 解析结果；不是 Markdown 时没有。
    fn active_markdown(&self) -> Option<&MarkdownDocument> {
        let tab = self.active_editor_tab().filter(|tab| tab.is_markdown())?;
        self.render_cache.markdown_docs.get(&tab.id)
    }

    /// 丢掉已关闭标签页的 Markdown 解析结果。
    fn forget_closed_markdown(&mut self) {
        if self.render_cache.markdown_docs.is_empty() {
            return;
        }

        let panes = &self.store.state().editor.panes;
        let open: FxHashSet<TabId> = panes.iter().flat_map(|p| &p.tabs).map(|t| t.id).collect();
        self.render_cache
            .markdown_docs
            .retain(|tab_id, _| open.contains(tab_id));
    }
}

impl Workbench {
    pub fn handle_input(&mut self, event: &InputEvent) -> EventResult {
        let _scope = perf::scope("view.input");
        let result = input::handle_input(self, event);
        self.take_exit().unwrap_or(result)
    }

    pub fn render(&mut self, backend: &mut dyn Backend, area: Rect) {
        let _scope = perf::scope("view.render");
        render::render(self, backend, area);
    }
}
