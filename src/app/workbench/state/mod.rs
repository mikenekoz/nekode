//! 工作台状态分组：把原本平铺在 `Workbench` 上的字段按职责收进子结构，
//! 降低上帝结构体的字段数，并让 render / interaction 各自依赖清晰的状态簇。
//!
//! 字段统一用 `pub(in crate::app::workbench)`，保持与原先"私有字段、由后代模块
//! （render/interaction/...）直接访问"等价的可见性，不对外泄漏。

mod background;
mod formula;
mod frame_layout;
mod git;
mod interaction;
mod lsp_sync;
mod mascot;
mod minimap;
mod notes;
mod outline;
mod picture;
mod preview;
mod render_cache;
mod review;
mod smooth_scroll;
mod theme;
mod ui_display;
mod vim;

pub(in crate::app::workbench) use background::Background;
pub(in crate::app::workbench) use formula::FormulaState;
pub(in crate::app::workbench) use frame_layout::{FrameLayout, StartAction, MAX_RECENT};
pub(in crate::app::workbench) use git::GitState;
pub(in crate::app::workbench) use interaction::InteractionState;
pub(in crate::app::workbench) use lsp_sync::LspSyncState;
pub(in crate::app::workbench) use mascot::{picture_path, MascotState};
pub(in crate::app::workbench) use minimap::MinimapState;
pub(in crate::app::workbench) use notes::NotedFiles;
pub(in crate::app::workbench) use outline::OutlineState;
pub(in crate::app::workbench) use picture::{is_picture, PictureState};
pub(in crate::app::workbench) use preview::PreviewState;
pub(in crate::app::workbench) use render_cache::RenderCache;
pub(in crate::app::workbench) use review::{OpenText, Revert, ReviewState, MAX_REVIEWED_FILES};
pub(in crate::app::workbench) use smooth_scroll::{ScrollAxis, ScrollTarget, SmoothScroll};
pub(in crate::app::workbench) use theme::ThemeState;
pub(in crate::app::workbench) use ui_display::{
    HoverApproach, IdleHoverTarget, PressedInHover, ShownHover, UiDisplayState,
};
pub(in crate::app::workbench) use vim::{Step, VimInput};
