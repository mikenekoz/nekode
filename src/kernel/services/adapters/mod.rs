//! Service adapters: OS/runtime specific implementations (IO/async).

pub mod clipboard;
pub mod disk_cache;
pub mod file_watcher;
pub mod git;
pub mod keybinding;
pub mod lsp;
pub mod recent_files;
pub mod runtime;
pub mod search;
pub mod session;
pub mod settings;
mod workspace_file;

pub use clipboard::ClipboardService;
pub use disk_cache::DiskCache;
pub use file_watcher::{Expected, FileWatchEvent, FileWatcherService, SeenVersion};
pub use git::{
    text_on_disk, Blob, ChangedFile, CommittedChange, CopyStep, GitRepo, HeadStamp, Snapshot,
};
pub use keybinding::{KeybindingContext, KeybindingService};
pub use lsp::{LspLaunchSettings, LspServerSettings, LspService, UnsavedFiles};
pub use recent_files::RecentFiles;
pub use runtime::{free_copy_name, is_same_entry, AppMessage, AsyncRuntime, FileOp, Task};
pub use session::{SavedSession, SavedTab};
pub use settings::{ensure_settings_file, get_settings_path};
