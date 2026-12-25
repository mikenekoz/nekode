//! 工作台模块：统一管理视图和输入分发

use crate::core::event::InputEvent;
use crate::core::vim::VimMode;
use crate::core::Command;
use crate::core::{env, perf};
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::lsp_status::LspServerStatus;
use crate::kernel::services::adapters::{
    AppMessage, AsyncRuntime, ClipboardService, DiskCache, FileOp, FileWatcherService,
    KeybindingService, LspLaunchSettings, LspService, RecentFiles, SeenVersion, Snapshot, Task,
};
use crate::kernel::services::ports::{EditorConfig, GlobalSearchMessage};
use crate::kernel::services::KernelServiceHost;
use crate::kernel::state::Viewing;
use crate::kernel::{Action as KernelAction, EditorAction, Store};
use crate::models::{build_file_tree, FileTree};
use crate::tui::osc52::Osc52Env;
use crate::tui::window::Progress;
use crate::ui::backend::Backend;
use crate::ui::core::color_support::{detect_terminal_color_support, TerminalColors};
use crate::ui::core::geom::Rect;
use crate::views::markdown::MarkdownDocument;
use crate::views::{ExplorerView, TabRow};
use rustc_hash::FxHashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod bridge;
mod commit;
mod dnd_rules;
mod input;
mod interaction;
mod layer;
mod lsp;
mod mouse;
mod mouse_tracker;
mod render;
mod session;
mod settings;
mod state;
#[cfg(test)]
#[path = "../../../tests/unit/app/workbench.rs"]
mod tests;
mod tick;
mod util;

use commit::CommitWindow;
use session::SessionState;
use settings::{settings_enabled, with_env_lsp_command, SettingsFile};
use state::{
    is_picture, FormulaState, FrameLayout, GitState, InteractionState, LspSyncState, MascotState,
    MinimapState, NotedFiles, OutlineState, PictureState, PreviewState, RenderCache, ReviewState,
    ScrollAxis, SmoothScroll, ThemeState, UiDisplayState, VimInput,
};

const STATUS_HEIGHT: u16 = 1;
const SIDEBAR_WIDTH_PERCENT: u16 = 20;
const SIDEBAR_MIN_WIDTH: u16 = 20;
const MAX_KERNEL_BUS_DRAIN_PER_TICK: usize = 256;
const OUTLINE_IDLE_DELAY: Duration = Duration::from_millis(200);
const HOVER_IDLE_DELAY: Duration = Duration::from_millis(500);
/// 鼠标离开单词之后，悬浮窗还等它这么久，好让人移进去点。
const HOVER_LEAVE_DELAY: Duration = Duration::from_millis(400);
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
    /// 另开一个窗口看历史提交，见 [`Workbench::open_commit`]。
    ViewCommit,
    /// 看完了，回到原来的窗口，见 [`Workbench::return_from`]。
    LeaveCommit,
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

fn lsp_enabled() -> bool {
    if env::flag("NEKODE_DISABLE_LSP") {
        return false;
    }

    if cfg!(test) {
        return std::env::var("NEKODE_LSP_COMMAND")
            .ok()
            .as_deref()
            .map(str::trim)
            .is_some_and(|v| !v.is_empty());
    }

    true
}

fn watch(root: &Path) -> Option<FileWatcherService> {
    FileWatcherService::new(root)
        .inspect_err(|error| tracing::warn!(%error, "File watcher unavailable"))
        .ok()
}

pub struct Workbench {
    store: Store,
    explorer: ExplorerView,
    clipboard_unavailable_warned: bool,
    settings: SettingsFile,
    last_input_at: Instant,
    ui: UiDisplayState,
    lsp_sync: LspSyncState,
    theme: ThemeState,
    ui_runtime: crate::ui::core::runtime::UiRuntime,
    ui_tree: crate::ui::core::tree::UiTree,
    /// 这两个放在 `runtime` 前面：退出时先叫停，`runtime` 才不会等它们做完。
    global_search: Option<Task<GlobalSearchMessage>>,
    /// 快速打开要用的文件清单。
    file_listing: Option<Task<Vec<String>>>,
    runtime: AsyncRuntime,
    kernel_services: KernelServiceHost,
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
    smooth_scroll: SmoothScroll,
    vim: VimInput,
    scroll_axis: ScrollAxis,
    outline: OutlineState,
    minimap: MinimapState,
    pictures: PictureState,
    formulas: FormulaState,
    mascot: MascotState,
    git: GitState,
    review: ReviewState,
    noted_files: NotedFiles,
    preview: PreviewState,
    recent_files: RecentFiles,
    session: SessionState,
    commit: CommitWindow,
}

impl Workbench {
    pub fn new(root_path: &Path, runtime: AsyncRuntime) -> std::io::Result<Self> {
        Self::build(root_path, None, runtime)
    }

    /// `snapshot` 是要看的历史提交，这时 `root_path` 在它的拷贝里。
    fn build(
        root_path: &Path,
        snapshot: Option<Arc<Snapshot>>,
        runtime: AsyncRuntime,
    ) -> std::io::Result<Self> {
        let file_tree = match &snapshot {
            // 代码还没抄好，到齐了再读。
            Some(_) => FileTree::new(root_path.to_path_buf()),
            None => build_file_tree(root_path)?,
        };
        let absolute_root = file_tree.absolute_root().to_path_buf();
        let terminal_colors = TerminalColors {
            support: detect_terminal_color_support(),
            palette: Default::default(),
        };

        let is_remote = Osc52Env::detect().is_ssh;
        let minimap = MinimapState::new(is_remote, runtime.tokio_handle(), runtime.wakeup());
        let pictures = PictureState::new(runtime.tokio_handle(), runtime.wakeup());
        let formulas = FormulaState::new(runtime.tokio_handle(), runtime.wakeup());
        let start_pictures = settings_enabled().then(|| DiskCache::named("start_picture"));
        let mascot = MascotState::new(
            start_pictures.flatten(),
            runtime.tokio_handle(),
            runtime.wakeup(),
        );
        let (executor, wakeup) = (runtime.tokio_handle(), runtime.wakeup());
        let git = match snapshot.clone() {
            Some(snapshot) => GitState::of_commit(snapshot, executor, wakeup),
            None => GitState::new(&absolute_root, executor, wakeup),
        };
        let review = ReviewState::new(snapshot.clone(), runtime.tokio_handle(), runtime.wakeup());
        let commit = CommitWindow::new(snapshot.clone(), runtime.tokio_handle(), runtime.wakeup());
        let mut kernel_services = KernelServiceHost::new(runtime.wakeup());
        let _ = kernel_services.register(ClipboardService::new());
        let _ = kernel_services.register(KeybindingService::new());
        if lsp_enabled() {
            let ctx = kernel_services.context();
            let launch = with_env_lsp_command(LspLaunchSettings::default());
            let service = LspService::new(absolute_root.clone(), launch, ctx);
            let service = match &snapshot {
                Some(_) => service.for_reading(),
                None => service,
            };
            let _ = kernel_services.register(service);
        }

        let completion_ranker =
            crate::kernel::services::adapters::settings::load_completion_ranker();
        let watched = snapshot.is_none().then(|| absolute_root.clone());
        let recent_files = RecentFiles::load(
            absolute_root.clone(),
            // 看历史提交时打开过什么，过后就不用记得了。
            (settings_enabled() && snapshot.is_none())
                .then(RecentFiles::default_storage)
                .flatten(),
        );
        let mut state =
            crate::kernel::AppState::new(absolute_root, file_tree, EditorConfig::default());
        state.viewing = snapshot.map(|snapshot| Viewing {
            commit: snapshot.commit.clone(),
            workspace: snapshot.workspace.clone(),
        });
        let store = Store::new(state).with_completion_ranker(completion_ranker);
        let lsp_open_paths_version = store.state().editor.open_paths_version;
        let file_watcher_open_paths_version = store.state().editor.open_paths_version;

        let mut workbench = Self {
            store,
            explorer: ExplorerView::new(),
            clipboard_unavailable_warned: false,
            settings: SettingsFile::locate(),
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
            global_search: None,
            file_listing: None,
            runtime,
            kernel_services,
            frame_layout: FrameLayout::default(),
            render_cache: RenderCache::default(),
            interaction: InteractionState::default(),
            pending_definition_highlight: None,
            definition_jump_highlight: None,
            pending_restart: None,
            palette_refresh_requested: false,
            pending_completion_rank_save_deadline: None,
            file_watcher: watched.and_then(|root| watch(&root)),
            tab_row: TabRow::default(),
            smooth_scroll: SmoothScroll::new(is_remote),
            vim: VimInput::default(),
            scroll_axis: ScrollAxis::default(),
            outline: OutlineState::default(),
            minimap,
            pictures,
            formulas,
            mascot,
            git,
            review,
            noted_files: NotedFiles::default(),
            preview: PreviewState::default(),
            recent_files,
            session: SessionState::default(),
            commit,
        };

        workbench.maybe_warn_clipboard_unavailable();
        workbench.reload_settings();
        Ok(workbench)
    }

    pub fn take_palette_refresh_request(&mut self) -> bool {
        std::mem::take(&mut self.palette_refresh_requested)
    }

    /// 用户要退出或重启时，返回主循环该做的事。
    pub fn take_exit(&mut self) -> Option<EventResult> {
        if self.store.state().ui.should_quit {
            // 退出的只是看历史提交的窗口，原来的还在后面。
            return Some(match self.commit.snapshot {
                Some(_) => EventResult::LeaveCommit,
                None => EventResult::Quit,
            });
        }
        if let Some(root) = self.pending_restart.take() {
            return Some(EventResult::Restart(root));
        }
        self.commit
            .opened
            .is_some()
            .then_some(EventResult::ViewCommit)
    }

    /// 关掉之前把要留到下次的东西写进磁盘。
    pub fn save_for_next_time(&mut self) {
        self.flush_completion_rank_save();
        self.save_session();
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
        if self.read_from_commit(&path) {
            return;
        }
        if is_picture(&path) {
            self.pictures.view(path);
        } else {
            self.mascot.hold(true);
            self.runtime.load_file(path);
        }
    }

    /// 打开文件；还没有这个文件就先开一个空的，存盘时才建。
    pub fn edit_file(&mut self, path: PathBuf) {
        if self.read_from_commit(&path) {
            return;
        }
        if is_picture(&path) {
            self.pictures.view(path);
        } else {
            self.mascot.hold(true);
            self.runtime.edit_file(path);
        }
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
                self.mascot.hold(false);
                self.dispatch_editor(EditorAction::OpenFile { path, content });
                self.run_command(Command::FocusEditor);
                self.apply_pending_revert();
            }
            AppMessage::FileMissing { path } => {
                self.mascot.hold(false);
                let label = self.store.state().relative_label(&path);
                self.dispatch_editor(EditorAction::OpenFile {
                    path,
                    content: String::new(),
                });
                self.run_command(Command::FocusEditor);
                self.dispatch_kernel(KernelAction::ShowInfo(format!("New file: {label}")));
            }
            AppMessage::FolderListed { typed, entries } => {
                self.dispatch_kernel(KernelAction::FolderListed { typed, entries });
            }
            AppMessage::SessionLoaded {
                tabs,
                active,
                storage,
            } => self.show_session(storage, tabs, active),
            AppMessage::FileSaved {
                path,
                success,
                revision,
                left,
            } => {
                if let Some(watcher) = self.file_watcher.as_mut() {
                    watcher.finish_write(&path, left);
                }
                if success {
                    if let Some(service) = self.kernel_services.get_mut::<LspService>() {
                        service.save_document(&path);
                    }

                    if self.settings.is(&path) {
                        self.reload_settings();
                    }
                }

                self.dispatch_editor(EditorAction::Saved {
                    path,
                    success,
                    revision,
                });
            }
            AppMessage::SaveRefused { path } => {
                if let Some(watcher) = self.file_watcher.as_mut() {
                    watcher.finish_write(&path, SeenVersion::now(&path));
                }
                self.dispatch_editor(EditorAction::FileExternallyModified { path: path.clone() });
                self.dispatch_kernel(KernelAction::SaveRefused(path));
            }
            AppMessage::FileCreated { path } => {
                self.dispatch_kernel(KernelAction::ExplorerPathCreated {
                    path: path.clone(),
                    is_dir: false,
                });
                self.run_command(Command::FocusEditor);
                self.dispatch_kernel(KernelAction::OpenPath(path));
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
            AppMessage::FileOpFailed { op, path, error } => {
                self.mascot.hold(false);
                tracing::warn!(?op, path = %path.display(), %error, "file operation failed");
                let verb = match op {
                    FileOp::Open => "open",
                    FileOp::Save => "save",
                    FileOp::Create => "create",
                    FileOp::Move => "move",
                    FileOp::Copy => "copy",
                    FileOp::Delete => "delete",
                    FileOp::Edit => "edit",
                };
                self.review.pending_revert = None;
                self.notify_failure(verb, &path, &error.to_string());
            }
            AppMessage::FileReloaded { request, content } => {
                self.dispatch_editor(EditorAction::FileReloaded { content, request });
            }
            AppMessage::ReloadFailed { request, error } => {
                let is_missing = error.kind() == std::io::ErrorKind::NotFound;
                if !is_missing {
                    self.notify_failure("reload", &request.path, &error.to_string());
                }
                self.dispatch_editor(EditorAction::ReloadFailed {
                    request,
                    is_missing,
                });
            }
            AppMessage::SyntaxParsed { tab_id, parsed } => {
                self.dispatch_editor(EditorAction::SyntaxParsed { tab_id, parsed });
            }
        }
    }

    /// 最近打开的文件。正在看的那个排在最后，这样直接回车就是回到上一个文件。
    fn recent_labels(&self) -> Vec<String> {
        let mut recent: Vec<String> = self
            .recent_files
            .existing()
            .map(|file| file.to_string_lossy().into_owned())
            .collect();
        let active = self.active_editor_tab().and_then(|tab| tab.path.as_deref());
        let active = active.map(|path| self.store.state().relative_label(path));
        recent.sort_by_key(|file| active.as_ref() == Some(file));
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
    pub fn bench_open_file(&mut self, path: PathBuf, content: String) {
        self.dispatch_editor(EditorAction::OpenFile { path, content });
    }

    /// 按终端的实际色彩能力与背景色重新派生配色；`new` 只能根据环境变量猜。
    pub fn set_terminal_colors(&mut self, colors: TerminalColors) {
        self.theme = ThemeState::new(colors);
    }

    fn active_editor_tab(&self) -> Option<&EditorTabState> {
        self.store.state().active_tab()
    }

    /// 现在按的字母是在打字，还是 vim 的命令。两样都不是，或者不用跟着换输入法时没有。
    pub fn takes_text(&self) -> Option<bool> {
        let follows = self.store.state().editor.config.vim_input_method;
        let mode = self.vim_mode().filter(|_| follows)?;
        Some(mode == VimMode::Insert)
    }

    /// 终端窗口的标题：当前文件与工作区名。
    pub fn window_title(&self) -> String {
        let root = &self.store.state().workspace_root;
        let workspace = root.file_name().unwrap_or(root.as_os_str());
        let mut workspace = workspace.to_string_lossy().into_owned();
        if let Some(viewing) = &self.store.state().viewing {
            workspace.push_str(&format!(" @{}", viewing.commit.short));
        }
        match self.active_editor_tab() {
            Some(tab) => {
                let mark = if tab.dirty { "● " } else { "" };
                format!("{mark}{} — {workspace}", tab.title)
            }
            None => workspace,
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

    /// 活动标签页是 Markdown 时，保证解析结果是最新的。
    fn refresh_active_markdown(&mut self) {
        let Some(tab) = self.store.state().active_tab().filter(|t| t.is_markdown()) else {
            return;
        };
        let docs = &mut self.render_cache.markdown_docs;
        if docs.get(&tab.id).map(MarkdownDocument::version) != Some(tab.edit_version) {
            let formulas = Some(self.formulas.shared.clone());
            let mut doc = MarkdownDocument::new(tab.buffer.rope(), tab.edit_version, formulas);
            if let Some(old) = docs.remove(&tab.id) {
                doc.reuse(old, tab.buffer.rope());
            }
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

        let tabs = &self.store.state().editor.pane.tabs;
        let open: FxHashSet<TabId> = tabs.iter().map(|tab| tab.id).collect();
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
