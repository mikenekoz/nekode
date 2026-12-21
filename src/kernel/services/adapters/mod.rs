//! Service adapters: OS/runtime specific implementations (IO/async).

pub mod clipboard;
pub mod file_watcher;
pub mod keybinding;
pub mod lsp;
pub mod perf;
pub mod recent_files;
pub mod runtime;
pub mod search;
pub mod settings;

pub use clipboard::ClipboardService;
pub use file_watcher::{FileWatchEvent, FileWatcherService};
pub use keybinding::{KeybindingContext, KeybindingService};
pub use lsp::LspService;
pub use recent_files::RecentFiles;
pub use runtime::{AppMessage, AsyncRuntime};
pub use search::{GlobalSearchService, SearchService, SearchTask};
pub use settings::{ensure_settings_file, get_settings_path};
