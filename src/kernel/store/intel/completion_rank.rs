//! 记住用过哪些补全，让最近用过的排在前面。

use crate::kernel::language::LanguageId;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

const MAX_ITEMS_PER_LANGUAGE: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompletionRanker {
    #[serde(default)]
    languages: Vec<LanguageHistory>,
    #[serde(skip)]
    dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LanguageHistory {
    language: LanguageId,
    frequency: UsedItems,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UsedItems {
    items: Vec<UsedItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UsedItem {
    label: String,
    kind: Option<u32>,
    /// 越大表示越晚用过。
    score: f64,
}

impl CompletionRanker {
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn clear_dirty(&mut self) {
        self.dirty = false;
    }

    pub fn record(&mut self, language: LanguageId, label: &str, kind: Option<u32>) {
        let known = self.languages.iter().position(|l| l.language == language);
        let index = known.unwrap_or_else(|| {
            self.languages.push(LanguageHistory {
                language,
                frequency: UsedItems::default(),
            });
            self.languages.len() - 1
        });
        let items = &mut self.languages[index].frequency.items;

        let latest = items.iter().map(|item| item.score).fold(0.0, f64::max);
        items.retain(|item| item.label != label || item.kind != kind);
        items.push(UsedItem {
            label: label.to_string(),
            kind,
            score: latest + 1.0,
        });
        if items.len() > MAX_ITEMS_PER_LANGUAGE {
            items.sort_by(|a, b| b.score.total_cmp(&a.score));
            items.truncate(MAX_ITEMS_PER_LANGUAGE);
        }
        self.dirty = true;
    }

    /// 这种语言用过的补全，值越大越晚用过。
    pub fn last_used(&self, language: LanguageId) -> FxHashMap<(&str, Option<u32>), u64> {
        self.languages
            .iter()
            .filter(|history| history.language == language)
            .flat_map(|history| &history.frequency.items)
            .map(|item| ((item.label.as_str(), item.kind), item.score as u64))
            .collect()
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/store/completion_rank.rs"]
mod tests;
