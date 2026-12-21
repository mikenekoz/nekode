use std::path::{Path, PathBuf};

use crate::kernel::language::LanguageId;
use crate::kernel::services::ports::LspClientKey;

// 每次查找都要沿目录逐层看标记文件；测试靠它确认一次按键没有重复查找。
#[cfg(test)]
thread_local! {
    pub(crate) static KEY_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn is_lsp_source_path(path: &Path) -> bool {
    LanguageId::from_path(path)
        .and_then(|l| l.server_kind())
        .is_some()
}

/// Resolves the LSP client key — `(server kind, nearest project root)` — for a file.
///
/// Capabilities and clients are keyed by `(server kind + root)` rather than by
/// server kind alone so a monorepo with multiple roots runs one client per root
/// instead of sharing (and misrouting) a single server.
pub fn client_key_for_path(
    workspace_root: &Path,
    path: &Path,
) -> Option<(LanguageId, LspClientKey)> {
    #[cfg(test)]
    KEY_LOOKUPS.with(|count| count.set(count.get() + 1));

    let language = LanguageId::from_path(path)?;
    let server = language.server_kind()?;
    let root = language_root_for_file(workspace_root, language, path);
    Some((language, LspClientKey { server, root }))
}

pub fn language_root_for_file(
    workspace_root: &Path,
    language: LanguageId,
    file_path: &Path,
) -> PathBuf {
    let Some(start_dir) = file_path.parent() else {
        return workspace_root.to_path_buf();
    };

    if !file_path.starts_with(workspace_root) {
        return workspace_root.to_path_buf();
    }

    find_nearest_marker_root(workspace_root, start_dir, language.markers())
}

fn find_nearest_marker_root(workspace_root: &Path, start_dir: &Path, markers: &[&str]) -> PathBuf {
    let mut cur = start_dir;
    loop {
        if cur.starts_with(workspace_root)
            && markers
                .iter()
                .any(|name| cur.join(name).try_exists().unwrap_or(false))
        {
            return cur.to_path_buf();
        }

        if cur == workspace_root {
            break;
        }
        match cur.parent() {
            Some(parent) => cur = parent,
            None => break,
        }
    }

    workspace_root.to_path_buf()
}
