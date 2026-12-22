//! 把 `Settings` 解析为键位 / 编辑器 / LSP 覆盖配置的纯函数。`Workbench::new`（首次注册
//! 服务）与 `tick::reload_settings`（热重载）共消费此结果，各自保留分歧副作用（前者注册
//! 新服务 + env override 优先，后者 dispatch + reconfigure），避免两份解析逐字漂移。

use crate::core::Command;
use crate::kernel::services::adapters::settings::parse_keybinding;
use crate::kernel::services::adapters::{
    KeybindingContext, KeybindingService, LspLaunchSettings, LspServerSettings,
};
use crate::kernel::services::ports::settings::LspSettings;
use crate::kernel::services::ports::{EditorConfig, LspServerKind, Settings};

pub(super) struct ParsedSettings {
    pub keybindings: KeybindingService,
    pub editor_config: EditorConfig,
    pub lsp_launch: LspLaunchSettings,
    pub outline_visible: bool,
}

pub(super) fn parse_settings(settings: Settings) -> ParsedSettings {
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
    }
}

fn lsp_launch_settings(settings: LspSettings) -> LspLaunchSettings {
    let command = |command: Option<String>| Some(non_blank(&command?)?.to_string());
    let args = |args: Vec<String>| {
        let args = args.iter().filter_map(|arg| non_blank(arg));
        args.map(str::to_string).collect::<Vec<_>>()
    };
    let servers = settings.servers.into_iter().filter_map(|(name, server)| {
        let settings = LspServerSettings {
            command: command(server.command),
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
#[path = "../../../tests/unit/app/workbench/settings_parse.rs"]
mod tests;
