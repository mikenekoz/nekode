//! Editor domain: headless state + actions.

mod action;
mod bracket;
mod diagnostics;
mod edit;
mod mouse;
mod outline;
mod reducer;
mod search;
mod state;
pub(crate) mod syntax;
mod syntax_highlight_cache;
mod viewport;

pub use crate::kernel::language::LanguageId;
pub use action::EditorAction;
pub use diagnostics::{TabDiagnostic, TabDiagnostics};
pub use outline::{
    outline_ancestors_at, outline_for_tab, outline_index_at, OutlineItem, OutlineKind,
};
pub(crate) use state::SnippetTabstop;
pub use state::{
    DiskSnapshot, DiskState, EditorPaneState, EditorState, EditorTabState, EditorViewportState,
    ReloadCause, ReloadRequest, SearchBarField, SearchBarMode, SearchBarState, TabId,
};
pub(crate) use syntax::compute_highlight_patches;
pub use syntax::{
    highlight_snippet, HighlightKind, HighlightSpan, SyntaxColorGroup, SyntaxHighlightPatch,
};
pub(crate) use viewport::clamp_and_follow;
pub use viewport::cursor_display_x_abs;
