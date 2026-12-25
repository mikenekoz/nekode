//! 语言服务器客户端：每种语言、每个工程各连一个服务器。

use crate::core::Service;
use crate::kernel::lsp_registry::{matters_to_server, ProjectRoots};
use crate::kernel::lsp_status::LspServerPhase;
use crate::kernel::services::adapters::file_watcher::DiskChange;
use crate::kernel::services::ports::{LspClientKey, LspServerKind, LspTextChange};
use crate::kernel::services::KernelServiceContext;
use crate::kernel::Action;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

mod answers;
mod convert;
mod definition_preview;
mod description;
mod launch;
mod process;
mod reader;
mod requests;
mod symbol_card;
mod sync;

use launch::{launch_plan, merged, python_args, reading_options};
use process::LspProcess;
use requests::InFlightRequests;
use symbol_card::HoverOrigin;
pub use symbol_card::UnsavedFiles;

/// 打开着的文档各是哪个版本。
type DocVersions = FxHashMap<PathBuf, u64>;

/// 用什么命令启动语言服务器；没指定的部分用自己找到的。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LspLaunchSettings {
    /// 命令和参数。指定了它，所有语言都用它。
    pub global: Option<(String, Vec<String>)>,
    pub servers: FxHashMap<LspServerKind, LspServerSettings>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LspServerSettings {
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub initialization_options: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct LaunchCommand {
    command: String,
    args: Vec<String>,
    initialization_options: Option<Value>,
}

pub struct LspService {
    workspace_root: PathBuf,
    roots: ProjectRoots,
    ctx: KernelServiceContext,
    launch: LspLaunchSettings,
    /// 代码只看不改，见 [`launch::reading_options`]。
    is_for_reading: bool,
    clients: FxHashMap<LspClientKey, LspClient>,
    /// 找过但没找到的服务器，不再反复查找；重新加载设置时清空。
    missing: FxHashSet<LspClientKey>,
}

impl LspService {
    pub fn new(
        workspace_root: PathBuf,
        launch: LspLaunchSettings,
        ctx: KernelServiceContext,
    ) -> Self {
        Self {
            workspace_root,
            roots: ProjectRoots::default(),
            ctx,
            launch,
            is_for_reading: false,
            clients: FxHashMap::default(),
            missing: FxHashSet::default(),
        }
    }

    /// 代码只看不改：不检查错误，换来快得多的跳转。
    pub fn for_reading(self) -> Self {
        Self {
            is_for_reading: true,
            ..self
        }
    }

    /// 先把看这些文件要用的服务器启动起来，每种语言一个，不等真的打开文件。
    pub fn prepare<'a>(&mut self, paths: impl IntoIterator<Item = &'a Path>) {
        let mut started = FxHashSet::default();
        for path in paths {
            let Some(client) = self.client_for(path) else {
                continue;
            };
            if started.insert(client.server) {
                client.ensure_started();
            }
        }
    }

    /// 启动方式变了就关掉所有服务器，用到时再按新的启动；返回有没有变。
    pub fn reconfigure(&mut self, launch: LspLaunchSettings) -> bool {
        self.missing.clear();
        if self.launch == launch {
            return false;
        }
        self.launch = launch;
        self.shutdown();
        self.clients.clear();
        true
    }

    fn launch_command(&self, key: &LspClientKey) -> Option<LaunchCommand> {
        if let Some((command, args)) = self.launch.global.clone() {
            return Some(LaunchCommand {
                command,
                args,
                initialization_options: None,
            });
        }
        let settings = self.launch.servers.get(&key.server).cloned();
        let settings = settings.unwrap_or_default();
        let plan = launch_plan(&self.workspace_root, key);
        let found = plan.command.map(|path| path.to_string_lossy().into_owned());
        // 只指定了用哪个 Python 服务器时，参数也跟着它。
        let args = match (key.server, &settings.command) {
            (LspServerKind::Python, Some(command)) => python_args(Some(Path::new(command))),
            _ => plan.args,
        };
        let default_args = || args.iter().map(|arg| arg.to_string()).collect();
        Some(LaunchCommand {
            command: settings.command.or(found)?,
            args: settings.args.unwrap_or_else(default_args),
            initialization_options: match self.is_for_reading {
                true => merged(reading_options(key.server), settings.initialization_options),
                false => settings.initialization_options,
            },
        })
    }

    /// 打开的整个文件夹：里面常有好几个 crate、好几个模块，互相用到的都是自己的代码。
    /// 服务器的根目录在它外面时，就只算那个目录。
    fn project_of(&self, root: &Path) -> PathBuf {
        match root.starts_with(&self.workspace_root) {
            true => self.workspace_root.clone(),
            false => root.to_path_buf(),
        }
    }

    /// 管 `path` 的那个服务器；不是源码文件，或者没有装服务器时为空。
    pub fn client_for(&mut self, path: &Path) -> Option<&mut LspClient> {
        let key = self.roots.client_key(&self.workspace_root, path)?;
        // 每次按键都会走到这里，而查找可能要启动子进程。
        if self.missing.contains(&key) {
            return None;
        }
        if !self.clients.contains_key(&key) {
            let Some(launch) = self.launch_command(&key) else {
                tracing::warn!(
                    server = ?key.server,
                    hint = launch_plan(&self.workspace_root, &key).install_hint,
                    "lsp server not found"
                );
                self.missing.insert(key.clone());
                self.ctx.dispatch(Action::LspServerPhase {
                    name: key.server.name(),
                    server: key.server,
                    root: key.root,
                    phase: LspServerPhase::NotFound,
                });
                return None;
            };
            let project = self.project_of(&key.root);
            let client = LspClient::new(key.clone(), project, launch, self.ctx.clone());
            self.clients.insert(key.clone(), client);
        }
        self.clients.get_mut(&key)
    }

    pub fn needs_sync(&mut self, path: &Path, version: u64) -> bool {
        self.client_for(path)
            .is_some_and(|client| client.needs_sync(path, version))
    }

    pub fn sync_document(
        &mut self,
        path: &Path,
        version: u64,
        changes: Vec<LspTextChange>,
        text: impl FnOnce() -> String,
    ) {
        if let Some(client) = self.client_for(path) {
            client.sync_document(path, version, changes, text);
        }
    }

    pub fn close_document(&mut self, path: &Path) {
        if let Some(client) = self.client_for(path) {
            client.close_document(path);
        }
    }

    pub fn save_document(&mut self, path: &Path) {
        if let Some(client) = self.client_for(path) {
            client.save_document(path);
        }
    }

    pub fn cancel_hover(&mut self) {
        self.clients.values_mut().for_each(LspClient::cancel_hover);
    }

    pub fn give_up_slow_usages(&mut self) {
        let clients = self.clients.values_mut();
        clients.for_each(LspClient::give_up_slow_usages);
    }

    /// 所有服务器都问一遍，除了 `unable` 里那些不会的。
    pub fn request_workspace_symbols(&mut self, query: &str, unable: &[LspClientKey]) {
        let clients = self.clients.iter_mut();
        for (_, client) in clients.filter(|(key, _)| !unable.contains(key)) {
            client.request_workspace_symbols(query.to_string());
        }
    }

    /// 磁盘上有文件变了，告诉正在运行、用得到它们的服务器。
    pub fn files_changed(&mut self, changes: &[(PathBuf, DiskChange)]) {
        for (key, client) in &mut self.clients {
            let changes = changes.iter().filter(|(path, _)| {
                path.starts_with(&key.root) && matters_to_server(key.server, path)
            });
            client.files_changed(changes);
        }
    }

    pub fn shutdown(&mut self) {
        self.clients.values_mut().for_each(LspClient::shutdown);
    }
}

impl Service for LspService {
    fn name(&self) -> &'static str {
        "LspService"
    }
}

/// 和一个语言服务器的连接。
pub struct LspClient {
    server: LspServerKind,
    root: PathBuf,
    /// 自己的代码都在这个文件夹里。
    project: PathBuf,
    launch: LaunchCommand,
    ctx: KernelServiceContext,
    process: Option<LspProcess>,
    /// 我们已经要求它关闭，不再重启。
    exiting: Arc<AtomicBool>,
    restart_attempts: u32,
    restart_backoff_until: Option<Instant>,
    next_id: i32,
    /// 服务器手里各个文档的版本。
    doc_versions: DocVersions,
    in_flight: Arc<Mutex<InFlightRequests>>,
    /// 正显示着说明的那次悬停。
    hover: Option<Arc<HoverOrigin>>,
}

impl LspClient {
    fn new(
        key: LspClientKey,
        project: PathBuf,
        launch: LaunchCommand,
        ctx: KernelServiceContext,
    ) -> Self {
        Self {
            server: key.server,
            root: key.root,
            project,
            launch,
            ctx,
            process: None,
            exiting: Arc::default(),
            restart_attempts: 0,
            restart_backoff_until: None,
            next_id: 1,
            doc_versions: DocVersions::default(),
            in_flight: Arc::default(),
            hover: None,
        }
    }

    /// 启动的到底是哪个程序。
    fn name(&self) -> &'static str {
        self.server.name_of_command(&self.launch.command)
    }

    /// 查一次引用很快，也不耽误别的请求。pyright 一次只能做一件事，查一次可能要几十秒，
    /// 其间悬停、跳转都没有反应。
    fn finds_usages_quickly(&self) -> bool {
        self.name() != "pyright"
    }

    fn next_id(&mut self) -> i32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

/// 别的线程崩了也照常使用，里面的数据每次都是整体改完的。
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "../../../../../tests/unit/kernel/services/adapters/lsp.rs"]
mod tests;
