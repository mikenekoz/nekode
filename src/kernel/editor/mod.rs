//! Editor domain: headless state + actions.

mod action;
mod bracket;
mod changes;
mod diagnostics;
mod edit;
mod indent;
mod lines;
mod motion;
mod mouse;
mod outline;
mod preview;
mod reducer;
mod search;
mod snippet;
mod state;
mod symbol;
pub(crate) mod syntax;
mod viewport;
mod vim;

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/marked.rs"]
mod marked;

pub use crate::kernel::language::LanguageId;
pub use action::EditorAction;
pub use changes::{LineChange, OldRow, TabChanges};
pub use diagnostics::{TabDiagnostic, TabDiagnostics};
pub use outline::{
    outline_ancestors_at, outline_for_tab, outline_index_at, OutlineItem, OutlineKind,
};
pub use preview::{Preview, PreviewSpan};
pub use snippet::{Snippet, Tabstop};
pub use state::{
    DiskState, EditorPaneState, EditorState, EditorTabState, EditorViewportState, ReloadCause,
    ReloadRequest, SearchBarField, SearchBarMode, SearchBarState, TabId,
};
pub use symbol::{find_word, CodeLine, SourceFile, Symbol, SymbolKind, TypeDetail, TypeName};
pub use syntax::{
    highlight_lines, CodeSnippet, HighlightKind, HighlightSpan, ParseJob, ParsedSyntax, SyntaxTrees,
};
pub use viewport::{cursor_column, ExtraRows, ScreenRow};
pub use vim::{Clip, Registers, VimState, UNNAMED};
