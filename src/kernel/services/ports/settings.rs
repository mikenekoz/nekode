use serde::{Deserialize, Serialize};

use super::config::EditorConfig;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Settings {
    #[serde(default)]
    pub keybindings: Vec<KeybindingRule>,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub editor: EditorConfig,
    #[serde(default)]
    pub lsp: LspSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LspSettings {
    /// LSP server command (e.g. "rust-analyzer" or "/usr/bin/rust-analyzer").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Extra arguments passed to the LSP server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Per-server overrides keyed by server name (e.g. "gopls", "pyright", "tsls").
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub servers: BTreeMap<String, LspServerConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LspServerConfig {
    /// LSP server command override for this language server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Extra args override. When omitted, nekode uses server-specific defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Optional initialization options forwarded to the server as-is.
    ///
    /// Useful for server-specific knobs such as semantic token behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialization_options: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// 启动时是否在侧栏下方显示当前文件的大纲。
    pub outline: bool,
    /// 启动页上的图片：留空是自带的角色，`none` 是不显示，其余是图片路径。
    pub start_picture: String,
    /// 打开文件夹时，接着打开上次关掉时的标签页。
    pub restore_session: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            outline: true,
            start_picture: String::new(),
            restore_session: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeybindingRule {
    pub key: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}
