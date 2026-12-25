//! Service ports: traits + data contracts.

pub mod commit;
pub mod config;
pub mod dir_entry;
pub mod file_change;
pub mod lsp;
pub mod search;
pub mod settings;

pub use commit::Commit;
pub use config::EditorConfig;
pub use dir_entry::DirEntryInfo;
pub use file_change::FileChange;
pub use lsp::{
    LspClientKey, LspCodeAction, LspCommand, LspCompletionItem, LspCompletionTriggerContext,
    LspCompletionTriggerKind, LspFoldingRange, LspHoverBlock, LspInlayHint, LspInsertTextFormat,
    LspMarkup, LspParameterLabel, LspPosition, LspPositionEncoding, LspRange,
    LspResolvedCompletion, LspResourceOp, LspServerCapabilities, LspServerKind,
    LspSignatureHelpPayload, LspSignatureInfo, LspTextChange, LspTextEdit, LspWorkspaceEdit,
    LspWorkspaceFileEdit,
};
pub use search::{FileMatches, FoundLine, GlobalSearchMessage};
pub use settings::Settings;
