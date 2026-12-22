//! nekode - TUI 文本编辑器库

#[cfg(not(unix))]
compile_error!("nekode runs on macOS and Linux only");

pub mod core;
pub mod kernel;
pub mod models;

#[cfg(feature = "tui")]
pub mod app;
#[cfg(feature = "tui")]
pub mod tui;
#[cfg(feature = "tui")]
pub mod ui;
#[cfg(feature = "tui")]
pub mod views;

#[cfg(test)]
#[path = "../tests/unit/support.rs"]
mod test_support;
