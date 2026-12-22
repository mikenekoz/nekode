//! 核心框架模块
//!
//! 提供可扩展编辑器框架的核心抽象：
//! - Service: 服务注册与依赖注入
//! - Event: 统一事件定义
//! - Command: 命令系统

pub mod color;
pub mod command;
pub mod edit;
pub mod env;
pub mod escape;
pub mod event;
pub mod fuzzy;
pub mod grapheme;
pub mod isolate;
pub mod perf;
pub mod service;
pub mod text_input;
pub mod text_window;
pub mod vim;
pub mod wakeup;

pub use command::Command;
pub use service::{Service, ServiceRegistry};
