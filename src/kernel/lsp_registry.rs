//! 一个文件归哪个语言服务器管。

use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::kernel::language::LanguageId;
use crate::kernel::services::ports::{LspClientKey, LspServerKind};

/// 找到的工程根目录多久之后重新确认一次，好发现中途新建的 `Cargo.toml` 之类。
const RECHECK_AFTER: Duration = Duration::from_secs(2);

pub fn is_lsp_source_path(path: &Path) -> bool {
    LanguageId::from_path(path)
        .and_then(|l| l.server_kind())
        .is_some()
}

/// `server` 用不用得到这个文件：它管的源码，或者那种语言的工程文件。
pub fn matters_to_server(server: LspServerKind, path: &Path) -> bool {
    let language = match server {
        LspServerKind::RustAnalyzer => LanguageId::Rust,
        LspServerKind::Gopls => LanguageId::Go,
        LspServerKind::Pyright => LanguageId::Python,
        LspServerKind::TypeScriptLanguageServer => LanguageId::TypeScript,
        LspServerKind::Clangd => LanguageId::Cpp,
        LspServerKind::Jdtls => LanguageId::Java,
    };
    let is_marker = |name| language.markers().iter().any(|marker| name == *marker);
    LanguageId::from_path(path).and_then(LanguageId::server_kind) == Some(server)
        || path.file_name().is_some_and(is_marker)
}

/// 每个目录属于哪个工程。
///
/// 查找要沿目录逐层看有没有 `Cargo.toml` 这类文件，而每次按键都要问好几遍，所以记住结果。
#[derive(Debug, Default)]
pub struct ProjectRoots {
    known: RefCell<FxHashMap<(PathBuf, LanguageId), FoundRoot>>,
}

#[derive(Debug)]
struct FoundRoot {
    root: PathBuf,
    checked_at: Instant,
}

impl ProjectRoots {
    /// 管 `path` 的语言服务器。同一个工作区里有多个工程时，每个工程各用一个。
    pub fn client_key(&self, workspace_root: &Path, path: &Path) -> Option<LspClientKey> {
        self.client_key_at(workspace_root, path, Instant::now())
    }

    fn client_key_at(
        &self,
        workspace_root: &Path,
        path: &Path,
        now: Instant,
    ) -> Option<LspClientKey> {
        let language = LanguageId::from_path(path)?;
        let server = language.server_kind()?;
        let dir = path
            .parent()
            .filter(|dir| dir.starts_with(workspace_root))
            .unwrap_or(workspace_root);

        let mut known = self.known.borrow_mut();
        let found = known
            .entry((dir.to_path_buf(), language))
            .and_modify(|found| {
                if now.duration_since(found.checked_at) >= RECHECK_AFTER {
                    *found = FoundRoot::look_up(workspace_root, dir, language, now);
                }
            })
            .or_insert_with(|| FoundRoot::look_up(workspace_root, dir, language, now));
        Some(LspClientKey {
            server,
            root: found.root.clone(),
        })
    }
}

impl FoundRoot {
    /// 从 `dir` 往上找最近的工程文件，找不到就用工作区根目录。
    fn look_up(workspace_root: &Path, dir: &Path, language: LanguageId, now: Instant) -> Self {
        let has_marker = |dir: &Path| {
            let mut markers = language.markers().iter();
            markers.any(|name| dir.join(name).exists())
        };
        let root = dir
            .ancestors()
            .take_while(|dir| dir.starts_with(workspace_root))
            .find(|dir| has_marker(dir))
            .unwrap_or(workspace_root);
        Self {
            root: root.to_path_buf(),
            checked_at: now,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/lsp_registry.rs"]
mod tests;
