//! Editor domain: headless state + actions.

mod action;
mod bracket;
mod diagnostics;
mod edit;
mod lines;
mod mouse;
mod outline;
mod reducer;
mod search;
mod snippet;
mod state;
pub(crate) mod syntax;
mod viewport;

pub use crate::kernel::language::LanguageId;
pub use action::EditorAction;
pub use diagnostics::{TabDiagnostic, TabDiagnostics};
pub use outline::{
    outline_ancestors_at, outline_for_tab, outline_index_at, OutlineItem, OutlineKind,
};
pub use snippet::{Snippet, Tabstop};
pub use state::{
    DiskState, EditorPaneState, EditorState, EditorTabState, EditorViewportState, ReloadCause,
    ReloadRequest, SearchBarField, SearchBarMode, SearchBarState, TabId,
};
pub use syntax::{
    highlight_lines, highlight_snippet, HighlightKind, HighlightSpan, ParseJob, ParsedSyntax,
    SyntaxTrees,
};
pub use viewport::cursor_display_x_abs;
