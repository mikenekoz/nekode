//! 数据模型层

pub mod cursor;
pub mod edit_history;
pub mod file_tree;
pub mod selection;
pub mod substitute;
pub mod text_buffer;
pub mod text_change;
pub mod text_diff;
pub mod text_search;

pub use cursor::{Cursor, Pos};
pub use edit_history::{EditHistory, HistoryStep, Revision};
pub use file_tree::{
    build_file_tree, should_ignore, FileTree, FileTreeRow, LoadState, NodeId, NodeKind,
};
pub use selection::{Granularity, Selection};
pub use substitute::{Replacement, Substitution};
pub use text_buffer::{slice_to_cow, TextBuffer};
pub use text_change::TextChange;
pub use text_diff::{diff_edited, diff_lines, diff_words, line_at, rows_after, update_diff, Hunk};
pub use text_search::{Match, Matcher, SearchQuery};
