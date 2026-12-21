//! 工作台模块：统一管理视图和输入分发

use crate::core::event::InputEvent;
use crate::core::wakeup::WakeupSender;
use crate::core::Command;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::lsp_status::LspServerStatus;
use crate::kernel::services::adapters::lsp::LspServerCommandOverride;
use crate::kernel::services::adapters::perf;
use crate::kernel::services::adapters::{AppMessage, AsyncRuntime, RecentFiles};
use crate::kernel::services::adapters::{
    ClipboardService, ConfigService, FileWatcherService, GlobalSearchService, GlobalSearchTask,
    KeybindingService, LspService, SearchService, SearchTask,
};
use crate::kernel::services::ports::{
    EditorConfig, GlobalSearchMessage, LspServerKind, SearchMessage,
};
use crate::kernel::services::KernelServiceHost;
use crate::kernel::{Action as KernelAction, EditorAction, FocusTarget, Store};
use crate::models::build_file_tree;
use crate::tui::view::{EventResult, View};
use crate::tui::window::Progress;
use crate::ui::backend::Backend;
use crate::ui::core::color_support::{
    detect_terminal_color_support, TerminalColors, TerminalPalette,
};
use crate::ui::core::geom::Rect;
use crate::views::doc::RenderCache as DocRenderCache;
use crate::views::ExplorerView;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime};

mod bridge;
mod dnd_rules;
mod input;
mod interaction;
mod mouse;
mod mouse_route;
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
    FrameLayout, InteractionState, LspSyncState, OutlineState, PreviewState, RenderCache,
    ThemeState, UiDisplayState,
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

#[derive(Debug, Clone)]
struct PendingRestart {
    path: PathBuf,
    hard: bool,
}

#[derive(Debug, Clone)]
struct PendingDefinitionHighlight {
    path: PathBuf,
    row: usize,
    armed_at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct DefinitionJumpHighlight {
    pane: usize,
    tab_id: TabId,
    row: usize,
    started_at: Instant,
}

fn env_truthy(key: &str) -> bool {
    matches!(
        std::env::var(key)
            .ok()
            .as_deref()
            .map(str::trim)
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("1") | Some("true") | Some("yes") | Some("on")
    )
}

/// 当前活动标签页。只借用 `store`，调用方可以同时改 `Workbench` 的其他字段。
fn active_tab(store: &Store) -> Option<&EditorTabState> {
    let state = store.state();
    state
        .editor
        .pane(state.ui.editor_layout.active_pane)?
        .active_tab()
}

fn settings_enabled() -> bool {
    !cfg!(test) && !env_truthy("ZCODE_DISABLE_SETTINGS")
}

fn lsp_enabled() -> bool {
    if env_truthy("ZCODE_DISABLE_LSP") {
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

#[derive(Debug, Default)]
struct HoverPopupRenderState {
    last_request: Option<(PathBuf, u32, u32, u64)>,
    last_anchor: Option<(u16, u16)>,
    target: Option<IdleHoverTarget>,
    scroll: usize,
    total_lines: usize,
    last_area: Option<Rect>,
    render_cache: DocRenderCache,
}

#[derive(Debug, Default)]
struct CompletionDocState {
    scroll: usize,
    total_lines: usize,
    key: Option<CompletionDocKey>,
    last_area: Option<Rect>,
    render_cache: DocRenderCache,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EditorScrollbarDragState {
    pane: usize,
    grab_offset: u16,
}

#[derive(Debug, Default)]
struct ViewportCache {
    editor_content_sizes: Vec<(u16, u16)>,
    applied_editor_content_sizes: Vec<(u16, u16)>,
    explorer_view_height: Option<u16>,
    applied_explorer_view_height: Option<u16>,
    search_panel_results_height: Option<u16>,
    applied_search_panel_results_height: Option<u16>,
    problems_panel_height: Option<u16>,
    applied_problems_panel_height: Option<u16>,
    locations_panel_height: Option<u16>,
    applied_locations_panel_height: Option<u16>,
    code_actions_panel_height: Option<u16>,
    applied_code_actions_panel_height: Option<u16>,
    symbols_panel_height: Option<u16>,
    applied_symbols_panel_height: Option<u16>,
}

pub struct Workbench {
    store: Store,
    explorer: ExplorerView,
    editor_search_tasks: Vec<Option<SearchTask>>,
    editor_search_rx: Vec<Option<Receiver<SearchMessage>>>,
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
    global_search_task: Option<GlobalSearchTask>,
    global_search_rx: Option<Receiver<GlobalSearchMessage>>,
    frame_layout: FrameLayout,
    render_cache: RenderCache,
    interaction: InteractionState,
    pending_definition_highlight: Option<PendingDefinitionHighlight>,
    definition_jump_highlight: Option<DefinitionJumpHighlight>,
    pending_restart: Option<PendingRestart>,
    /// 用户要求重新读取终端配色；只有主循环能安全地询问终端。
    palette_refresh_requested: bool,
    pending_completion_rank_save_deadline: Option<Instant>,
    file_watcher: Option<FileWatcherService>,
    outline: OutlineState,
    preview: PreviewState,
    recent_files: RecentFiles,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CompletionDocKey {
    pane: usize,
    path: PathBuf,
    version: u64,
    selected: usize,
}

#[derive(Debug, Clone, Copy)]
struct IdleHoverTarget {
    pane: usize,
    row: usize,
    col: usize,
    anchor: (u16, u16),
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

        if settings_enabled() {
            if let Some(settings) = crate::kernel::services::adapters::settings::load_settings() {
                let parsed = settings_parse::parse_settings(settings);
                keybindings = parsed.keybindings;
                editor_config = parsed.editor_config;
                lsp_settings_override = parsed.lsp_settings_override;
                lsp_server_overrides = parsed.lsp_server_overrides;
                outline_visible = parsed.outline_visible;
            }
        }

        let terminal_colors = TerminalColors {
            support: detect_terminal_color_support(),
            palette: TerminalPalette::default(),
        };

        let mut kernel_services = KernelServiceHost::new();
        if let Some(wakeup) = wakeup {
            kernel_services.set_wakeup(wakeup);
        }
        let _ = kernel_services.register(ClipboardService::new());
        let _ = kernel_services.register(SearchService::new(runtime.tokio_handle().clone()));
        let _ = kernel_services.register(GlobalSearchService::new(runtime.tokio_handle().clone()));
        let _ = kernel_services.register(ConfigService::with_editor_config(editor_config.clone()));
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
        let mut store = Store::new_with_ranker(
            crate::kernel::AppState::new(absolute_root, file_tree, editor_config),
            completion_ranker,
        );
        let _ = store.dispatch(KernelAction::SetOutlineVisible(outline_visible));
        let panes = store.state().ui.editor_layout.panes.max(1);
        let lsp_open_paths_version = store.state().editor.open_paths_version;
        let file_watcher_open_paths_version = store.state().editor.open_paths_version;

        let mut workbench = Self {
            store,
            explorer: ExplorerView::new(),
            editor_search_tasks: std::iter::repeat_with(|| None).take(panes).collect(),
            editor_search_rx: std::iter::repeat_with(|| None).take(panes).collect(),
            clipboard_unavailable_warned: false,
            settings_path,
            last_settings_check: Instant::now(),
            last_settings_modified,
            last_input_at: Instant::now(),
            ui: UiDisplayState::new(),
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
            global_search_task: None,
            global_search_rx: None,
            frame_layout: FrameLayout::default(),
            render_cache: RenderCache {
                viewport: ViewportCache {
                    editor_content_sizes: vec![(0, 0); panes],
                    applied_editor_content_sizes: vec![(0, 0); panes],
                    ..ViewportCache::default()
                },
                ..RenderCache::default()
            },
            interaction: InteractionState {
                editor_mouse: (0..panes)
                    .map(|_| mouse_tracker::EditorMouseTracker::new())
                    .collect(),
                ..InteractionState::default()
            },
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
            outline: OutlineState::default(),
            preview: PreviewState::default(),
            recent_files,
        };

        workbench.maybe_warn_clipboard_unavailable();
        Ok(workbench)
    }

    pub fn take_palette_refresh_request(&mut self) -> bool {
        std::mem::take(&mut self.palette_refresh_requested)
    }

    pub fn take_pending_restart(&mut self) -> Option<(PathBuf, bool)> {
        if self.pending_restart.is_some() {
            self.flush_completion_rank_save();
        }
        self.pending_restart.take().map(|req| (req.path, req.hard))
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

    fn hover_popup_view_height(&self) -> usize {
        self.ui
            .hover_popup
            .last_area
            .map(|a| a.h.saturating_sub(2) as usize)
            .unwrap_or(0)
    }

    fn scroll_hover_popup_by(&mut self, delta_lines: isize) -> bool {
        let view_h = self.hover_popup_view_height();
        if view_h == 0 || self.ui.hover_popup.total_lines <= view_h {
            return false;
        }

        let max_scroll = self.ui.hover_popup.total_lines.saturating_sub(view_h);
        let next = if delta_lines < 0 {
            self.ui
                .hover_popup
                .scroll
                .saturating_sub(delta_lines.unsigned_abs())
        } else {
            (self.ui.hover_popup.scroll + delta_lines as usize).min(max_scroll)
        };

        if next == self.ui.hover_popup.scroll {
            return false;
        }
        self.ui.hover_popup.scroll = next;
        true
    }

    fn reset_hover_popup_scroll(&mut self) {
        self.ui.hover_popup.scroll = 0;
    }

    fn completion_doc_view_height(&self) -> usize {
        self.ui
            .completion_doc
            .last_area
            .map(|a| a.h.saturating_sub(2) as usize)
            .unwrap_or(0)
    }

    fn scroll_completion_doc_by(&mut self, delta_lines: isize) -> bool {
        let view_h = self.completion_doc_view_height();
        if view_h == 0 || self.ui.completion_doc.total_lines <= view_h {
            return false;
        }

        let max_scroll = self.ui.completion_doc.total_lines.saturating_sub(view_h);
        let next = if delta_lines < 0 {
            self.ui
                .completion_doc
                .scroll
                .saturating_sub(delta_lines.unsigned_abs())
        } else {
            (self.ui.completion_doc.scroll + delta_lines as usize).min(max_scroll)
        };

        if next == self.ui.completion_doc.scroll {
            return false;
        }
        self.ui.completion_doc.scroll = next;
        true
    }

    fn reset_completion_doc_scroll(&mut self) {
        self.ui.completion_doc.scroll = 0;
    }

    /// 完整重置 completion-doc 浮层状态（滚动 / 行数 / 缓存键 / 区域 / 渲染缓存），
    /// completion 会话结束时调用。等价整体赋 `CompletionDocState::default()`。
    fn reset_completion_doc_state(&mut self) {
        self.ui.completion_doc = CompletionDocState::default();
    }

    pub(super) fn open_settings(&mut self) {
        if !settings_enabled() {
            return;
        }

        let path = match crate::kernel::services::adapters::ensure_settings_file() {
            Ok(path) => path,
            Err(e) => {
                tracing::error!(error = %e, "ensure_settings_file failed");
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
                let _ = self.dispatch_kernel(KernelAction::DirLoaded { path, entries });
            }
            AppMessage::DirLoadError { path, error } => {
                tracing::warn!(path = %path.display(), error = %error, "load_dir failed");
                let _ = self.dispatch_kernel(KernelAction::DirLoadError { path });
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
                let _ = self.dispatch_kernel(KernelAction::Editor(EditorAction::OpenFile {
                    pane,
                    path,
                    content,
                }));
                let _ = self.dispatch_kernel(KernelAction::RunCommand(Command::FocusEditor));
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

                let _ = self.dispatch_kernel(KernelAction::Editor(EditorAction::Saved {
                    pane,
                    path,
                    success,
                    head,
                }));
            }
            AppMessage::FileError { path, error } => {
                tracing::error!(path = %path.display(), error = %error, "load_file failed");
            }
            AppMessage::PathCreated { path, is_dir } => {
                let _ = self.dispatch_kernel(KernelAction::ExplorerPathCreated { path, is_dir });
            }
            AppMessage::PathDeleted { path } => {
                let _ = self.dispatch_kernel(KernelAction::ExplorerPathDeleted { path });
            }
            AppMessage::PathRenamed { from, to } => {
                let _ = self.dispatch_kernel(KernelAction::ExplorerPathRenamed { from, to });
            }
            AppMessage::FsOpError {
                op,
                path,
                to,
                error,
            } => match to {
                Some(to) => tracing::warn!(
                    op = %op,
                    path = %path.display(),
                    to = %to.display(),
                    error = %error,
                    "workbench.fs_op_failed"
                ),
                None => tracing::warn!(
                    op = %op,
                    path = %path.display(),
                    error = %error,
                    "workbench.fs_op_failed"
                ),
            },
            AppMessage::FileReloaded { request, content } => {
                let _ = self.dispatch_kernel(KernelAction::Editor(EditorAction::FileReloaded {
                    content,
                    request,
                }));
            }
            AppMessage::SyntaxHighlightsComputed {
                tab_id,
                version,
                patches,
            } => {
                let _ = self.dispatch_kernel(KernelAction::Editor(
                    EditorAction::ApplySyntaxHighlightPatches {
                        tab_id,
                        version,
                        patches,
                    },
                ));
            }
        }
    }

    #[cfg(feature = "perf")]
    pub fn bench_run_command(&mut self, command: Command) {
        let _ = self.dispatch_kernel(KernelAction::RunCommand(command));
    }

    #[cfg(feature = "perf")]
    pub fn bench_set_active_pane(&mut self, pane: usize) {
        let _ = self.dispatch_kernel(KernelAction::EditorSetActivePane { pane });
    }

    #[cfg(feature = "perf")]
    pub fn bench_open_file(&mut self, pane: usize, path: PathBuf, content: String) {
        let _ = self.dispatch_kernel(KernelAction::Editor(EditorAction::OpenFile {
            pane,
            path,
            content,
        }));
    }

    /// 按终端的实际色彩能力与背景色重新派生配色；`new` 只能根据环境变量猜。
    pub fn set_terminal_colors(&mut self, colors: TerminalColors) {
        self.theme = ThemeState::new(colors);
    }

    fn active_editor_tab(&self) -> Option<&EditorTabState> {
        active_tab(&self.store)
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

    /// 相对工作区根目录的路径，用于显示。
    fn relative_label(&self, path: &Path) -> String {
        path.strip_prefix(&self.store.state().workspace_root)
            .unwrap_or(path)
            .display()
            .to_string()
    }

    /// 换标签页时立刻换大纲；同一文件的编辑由 tick 在停止输入后更新。
    fn sync_outline_tab(&mut self) {
        let tab = active_tab(&self.store);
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

    pub fn lsp_command_config(&self) -> Option<(String, Vec<String>)> {
        let service = self.kernel_services.get::<LspService>()?;
        let (command, args) = service.command_config();
        Some((command.to_string(), args.to_vec()))
    }

    pub fn focus(&self) -> FocusTarget {
        self.store.state().ui.focus
    }

    pub fn sidebar_visible(&self) -> bool {
        self.store.state().ui.sidebar_visible
    }

    pub fn overlay_visible(&self) -> bool {
        self.store.state().ui.overlay.is_visible()
    }

    fn active_editor_pane(&self) -> usize {
        self.store.state().ui.editor_layout.active_pane
    }

    fn ensure_markdown_view_for_tab(
        &mut self,
        tab_id: TabId,
        is_markdown: bool,
        rope: &ropey::Rope,
        edit_version: u64,
    ) {
        if !is_markdown {
            self.render_cache.markdown_views.remove(&tab_id);
            return;
        }

        let view = self
            .render_cache
            .markdown_views
            .entry(tab_id)
            .or_insert_with(|| crate::views::editor::markdown_cache::MarkdownViewState::new(rope));
        view.ensure_current(rope, edit_version);
    }

    fn ensure_markdown_view_for_active_tab(&mut self, pane: usize) -> Option<TabId> {
        let (tab_id, edit_version, rope) = {
            let tab = self.store.state().editor.pane(pane)?.active_tab()?;
            if !tab.is_markdown() {
                self.render_cache.markdown_views.remove(&tab.id);
                return None;
            }
            (tab.id, tab.edit_version, tab.buffer.rope().clone())
        };
        self.ensure_markdown_view_for_tab(tab_id, true, &rope, edit_version);
        Some(tab_id)
    }

    fn markdown_doc_for_tab(
        &self,
        tab_id: TabId,
    ) -> Option<&crate::views::editor::markdown::MarkdownDocument> {
        self.render_cache
            .markdown_views
            .get(&tab_id)
            .map(|view| view.doc())
    }

    fn sync_markdown_views(&mut self) {
        if self.render_cache.markdown_views.is_empty() {
            return;
        }

        let mut open = FxHashSet::default();
        for pane in &self.store.state().editor.panes {
            for tab in &pane.tabs {
                open.insert(tab.id);
            }
        }
        self.render_cache
            .markdown_views
            .retain(|tab_id, _| open.contains(tab_id));
    }
}

impl View for Workbench {
    fn handle_input(&mut self, event: &InputEvent) -> EventResult {
        let _scope = perf::scope("view.input");
        let result = input::handle_input(self, event);
        if matches!(result, EventResult::Quit) {
            self.flush_completion_rank_save();
            return result;
        }
        if let Some((path, hard)) = self.take_pending_restart() {
            return EventResult::Restart { path, hard };
        }
        result
    }

    fn render(&mut self, backend: &mut dyn Backend, area: Rect) {
        let _scope = perf::scope("view.render");
        render::render(self, backend, area);
    }

    fn cursor_position(&self) -> Option<(u16, u16)> {
        render::cursor_position(self)
    }
}
