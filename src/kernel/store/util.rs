use crate::kernel::EditorState;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(super) fn resolve_renamed_path(
    mut path: PathBuf,
    renames: &HashMap<PathBuf, PathBuf>,
) -> PathBuf {
    let mut hops = 0usize;
    while let Some(next) = renames.get(&path).cloned() {
        if next == path {
            break;
        }
        path = next;
        hops += 1;
        if hops > 16 {
            break;
        }
    }
    path
}

pub(super) fn find_open_tab(
    editor: &EditorState,
    pane: usize,
    path: &Path,
) -> Option<(usize, usize)> {
    let index = editor
        .panes
        .get(pane)?
        .tabs
        .iter()
        .position(|tab| tab.path.as_deref() == Some(path))?;
    Some((pane, index))
}

pub(super) fn open_tabs_for_path(editor: &EditorState, path: &PathBuf) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (pane, pane_state) in editor.panes.iter().enumerate() {
        for (tab_index, tab) in pane_state.tabs.iter().enumerate() {
            if tab.path.as_ref() == Some(path) {
                out.push((pane, tab_index));
            }
        }
    }
    out
}

/// 值不同才写入，返回是否写了。
pub(super) fn update<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let changed = *slot != value;
    if changed {
        *slot = value;
    }
    changed
}
