//! 设置文件：找到它，读出来，发现它被改过。

use super::state::picture_path;
use super::Workbench;
use crate::core::{env, Command};
use crate::kernel::services::adapters::settings::{load_settings, parse_keybinding};
use crate::kernel::services::adapters::{
    ensure_settings_file, get_settings_path, KeybindingContext, KeybindingService,
    LspLaunchSettings, LspServerSettings, LspService,
};
use crate::kernel::services::ports::settings::LspSettings;
use crate::kernel::services::ports::{EditorConfig, LspServerKind, Settings};
use crate::kernel::Action as KernelAction;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const CHECK_INTERVAL: Duration = Duration::from_millis(500);

pub(super) fn settings_enabled() -> bool {
    !cfg!(test) && !env::flag("NEKODE_DISABLE_SETTINGS")
}

pub(super) struct SettingsFile {
    /// 不使用设置文件，或找不到放它的目录时没有。
    path: Option<PathBuf>,
    checked_at: Instant,
    /// 上次读的时候，文件是什么时间改的。
    read_version: Option<SystemTime>,
}

impl SettingsFile {
    /// 还没有设置文件就建一个。
    pub(super) fn locate() -> Self {
        let find = || ensure_settings_file().ok().or_else(get_settings_path);
        Self {
            path: settings_enabled().then(find).flatten(),
            checked_at: Instant::now(),
            read_version: None,
        }
    }

    pub(super) fn is(&self, path: &Path) -> bool {
        self.path.as_deref() == Some(path)
    }

    fn version(&self) -> Option<SystemTime> {
        std::fs::metadata(self.path.as_ref()?).ok()?.modified().ok()
    }

    /// 隔一会儿看一次，上次读过之后有没有被改。
    fn poll_changed(&mut self) -> bool {
        if self.path.is_none() || self.checked_at.elapsed() < CHECK_INTERVAL {
            return false;
        }
        self.checked_at = Instant::now();
        let version = self.version();
        version.is_some() && version != self.read_version
    }

    /// 不使用设置文件时是 `None`。
    fn read(&mut self) -> Option<Result<ParsedSettings, String>> {
        self.path.as_ref()?;
        self.read_version = self.version();
        Some(load_settings().map(parse_settings))
    }
}

impl Workbench {
    pub(super) fn poll_settings(&mut self) -> bool {
        self.settings.poll_changed() && self.reload_settings()
    }

    /// 读设置并立即生效；读不了就保持原样，并说明原因。
    pub(super) fn reload_settings(&mut self) -> bool {
        match self.settings.read() {
            None => return false,
            Some(Ok(settings)) => self.apply_settings(settings),
            Some(Err(reason)) => self.notify(reason),
        }
        true
    }

    fn apply_settings(&mut self, settings: ParsedSettings) {
        self.dispatch_kernel(KernelAction::SetOutlineVisible(settings.outline_visible));
        self.mascot.set_path(settings.start_picture);
        self.session.is_enabled = settings.restore_session;
        self.dispatch_kernel(KernelAction::EditorConfigUpdated {
            config: settings.editor_config,
        });
        if let Some(service) = self.kernel_services.get_mut::<KeybindingService>() {
            *service = settings.keybindings;
        }
        if let Some(service) = self.kernel_services.get_mut::<LspService>() {
            if service.reconfigure(with_env_lsp_command(settings.lsp_launch)) {
                self.lsp_sync.open_paths.clear();
                self.lsp_sync.open_paths_version = 0;
            }
        }
    }

    pub(super) fn open_settings(&mut self) {
        if !settings_enabled() {
            return;
        }
        match ensure_settings_file() {
            Ok(path) => {
                self.settings.path = Some(path.clone());
                self.runtime.load_file(path);
            }
            Err(error) => {
                tracing::error!(%error, "ensure_settings_file failed");
                self.notify(format!("Could not open settings: {error}"));
            }
        }
    }
}

/// 环境变量指定了服务器命令时，它优先于设置里写的。
pub(super) fn with_env_lsp_command(settings: LspLaunchSettings) -> LspLaunchSettings {
    let command = std::env::var("NEKODE_LSP_COMMAND").unwrap_or_default();
    let command = command.trim();
    if command.is_empty() {
        return settings;
    }
    let args = std::env::var("NEKODE_LSP_ARGS").unwrap_or_default();
    let args = args.split_whitespace().map(str::to_string).collect();
    LspLaunchSettings {
        global: Some((command.to_string(), args)),
        ..settings
    }
}

struct ParsedSettings {
    keybindings: KeybindingService,
    editor_config: EditorConfig,
    lsp_launch: LspLaunchSettings,
    outline_visible: bool,
    start_picture: Option<PathBuf>,
    restore_session: bool,
}

fn parse_settings(settings: Settings) -> ParsedSettings {
    let mut keybindings = KeybindingService::new();
    for rule in settings.keybindings {
        if let Some(key) = parse_keybinding(&rule.key) {
            let context = rule
                .context
                .as_deref()
                .and_then(KeybindingContext::parse)
                .unwrap_or(KeybindingContext::Global);
            if rule.command.trim().is_empty() {
                let _ = keybindings.unbind(context, &key);
            } else {
                keybindings.bind(context, key, Command::from_name(&rule.command));
            }
        }
    }

    ParsedSettings {
        keybindings,
        editor_config: settings.editor,
        lsp_launch: lsp_launch_settings(settings.lsp),
        outline_visible: settings.ui.outline,
        start_picture: picture_path(&settings.ui.start_picture),
        restore_session: settings.ui.restore_session,
    }
}

fn lsp_launch_settings(settings: LspSettings) -> LspLaunchSettings {
    let command = |command: Option<String>| Some(non_blank(&command?)?.to_string());
    let args = |args: Vec<String>| {
        let args = args.iter().filter_map(|arg| non_blank(arg));
        args.map(str::to_string).collect::<Vec<_>>()
    };
    let servers = settings.servers.into_iter().filter_map(|(name, server)| {
        // 写了 pyright 的设置，就是要用 pyright，哪怕装了 ty。
        let chosen = || {
            name.contains("pyright")
                .then(|| "pyright-langserver".to_string())
        };
        let settings = LspServerSettings {
            command: command(server.command).or_else(chosen),
            args: server.args.map(args),
            initialization_options: server.initialization_options,
        };
        Some((LspServerKind::from_settings_key(&name)?, settings))
    });
    LspLaunchSettings {
        servers: servers.collect(),
        global: command(settings.command).map(|command| (command, args(settings.args))),
    }
}

fn non_blank(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

#[cfg(test)]
#[path = "../../../tests/unit/app/workbench/settings.rs"]
mod tests;
