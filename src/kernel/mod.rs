//! Headless application core (state/action/effect).

pub mod action;
pub mod code_block;
pub mod command_line;
pub mod completion;
pub mod editor;
pub mod effect;
pub mod ex;
pub mod file_finder;
pub mod jumps;
pub mod language;
pub mod lsp_registry;
pub mod lsp_status;
pub mod notes;
pub mod panel;
pub mod search;
pub mod services;
pub mod state;
pub mod store;
pub mod symbol_card;
pub mod vim;

pub use action::Action;
pub use editor::{EditorAction, EditorState};
pub use effect::Effect;
pub use panel::list_selection::{ListPanel, ListSelectionState};
pub use panel::locations::LocationItem;
pub use panel::problems::{ProblemItem, ProblemRange, ProblemSeverity, ProblemsState};
pub use panel::symbols::SymbolItem;
pub use search::SearchResultItem;
pub use state::{AppState, DialogChoice, FocusTarget, InputDialogKind, OverlayKind, PendingAction};
pub use store::Store;
