//! 搜索服务模块
//!
//! - StreamSearcher: 流式搜索器 (Literal 模式，8KB 栈 buffer)
//! - SearchService: 单文件搜索服务 (编辑器内搜索)
//! - GlobalSearchService: 全局多文件搜索服务
//! - list_files: 工作区里的所有文件

mod global;
mod searcher;
mod service;
mod task;
mod walk;

fn count_byte(haystack: &[u8], needle: u8) -> usize {
    haystack.iter().filter(|&&byte| byte == needle).count()
}

pub use global::GlobalSearchService;
pub use searcher::{RopeReader, SearchConfig, StreamSearcher};
pub use service::SearchService;
pub use task::SearchTask;
pub use walk::list_files;
