//! 让服务器手里的文档内容和编辑器保持一致。

use super::convert::{language_id_for_path, lsp_version, path_to_url, text_change_event};
use super::LspClient;
use crate::kernel::services::adapters::file_watcher::DiskChange;
use crate::kernel::services::ports::LspTextChange;
use lsp_types::notification::{
    DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument, DidOpenTextDocument,
    DidSaveTextDocument,
};
use lsp_types::{FileChangeType, TextDocumentIdentifier};
use std::path::{Path, PathBuf};

impl LspClient {
    pub fn needs_sync(&self, path: &Path, version: u64) -> bool {
        self.doc_versions.get(path) != Some(&version)
    }

    /// `changes` 是上一个版本到 `version` 的改动，依次应用。没有，或者服务器手里不是上一个
    /// 版本，就发送全文。
    pub fn sync_document(
        &mut self,
        path: &Path,
        version: u64,
        mut changes: Vec<LspTextChange>,
        text: impl FnOnce() -> String,
    ) {
        if !self.ensure_started() || !self.needs_sync(path, version) {
            return;
        }
        let Some(uri) = path_to_url(path) else {
            return;
        };
        let known_version = self.doc_versions.insert(path.to_path_buf(), version);
        let Some(known_version) = known_version else {
            tracing::debug!(path = %path.display(), version, "lsp didOpen");
            return self.notify::<DidOpenTextDocument>(lsp_types::DidOpenTextDocumentParams {
                text_document: lsp_types::TextDocumentItem {
                    uri,
                    language_id: language_id_for_path(path).to_string(),
                    version: lsp_version(version),
                    text: text(),
                },
            });
        };

        if changes.is_empty() || known_version + 1 != version {
            changes = vec![LspTextChange {
                range: None,
                text: text(),
            }];
        }
        self.notify::<DidChangeTextDocument>(lsp_types::DidChangeTextDocumentParams {
            text_document: lsp_types::VersionedTextDocumentIdentifier {
                uri,
                version: lsp_version(version),
            },
            content_changes: changes.into_iter().map(text_change_event).collect(),
        });
    }

    pub(super) fn files_changed<'a>(
        &mut self,
        changes: impl Iterator<Item = &'a (PathBuf, DiskChange)>,
    ) {
        let changes = changes.filter_map(|(path, change)| {
            let kind = match change {
                DiskChange::Created => FileChangeType::CREATED,
                DiskChange::Changed => FileChangeType::CHANGED,
                DiskChange::Deleted => FileChangeType::DELETED,
            };
            Some(lsp_types::FileEvent::new(path_to_url(path)?, kind))
        });
        let changes: Vec<_> = changes.collect();
        if !changes.is_empty() {
            let params = lsp_types::DidChangeWatchedFilesParams { changes };
            self.notify::<DidChangeWatchedFiles>(params);
        }
    }

    pub fn close_document(&mut self, path: &Path) {
        if self.doc_versions.remove(path).is_none() {
            return;
        }
        if let Some(text_document) = path_to_url(path).map(TextDocumentIdentifier::new) {
            let params = lsp_types::DidCloseTextDocumentParams { text_document };
            self.notify::<DidCloseTextDocument>(params);
        }
    }

    pub fn save_document(&mut self, path: &Path) {
        if !self.doc_versions.contains_key(path) {
            return;
        }
        if let Some(text_document) = path_to_url(path).map(TextDocumentIdentifier::new) {
            self.notify::<DidSaveTextDocument>(lsp_types::DidSaveTextDocumentParams {
                text_document,
                text: None,
            });
        }
    }
}
