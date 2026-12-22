//! 在一段文字里查找：编辑器里的查找替换和全局搜索共用。

use regex::{Regex, RegexBuilder};

/// 一处匹配。`start`、`end`、`col` 都以字节计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub pattern: String,
    pub case_sensitive: bool,
    pub is_regex: bool,
    /// 前后都不能连着别的字。
    pub whole_word: bool,
}

impl SearchQuery {
    /// 正则写错时返回给用户看的说明。
    pub fn compile(&self) -> Result<Matcher, String> {
        let pattern = match self.is_regex {
            true => self.pattern.clone(),
            false => regex::escape(&self.pattern),
        };
        let pattern = match self.whole_word {
            true => format!(r"\b(?:{pattern})\b"),
            false => pattern,
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .crlf(true)
            .build();
        let regex = regex.map_err(|error| {
            // 完整的说明有好几行，还带着指出位置的箭头；最后一行才是原因。
            let error = error.to_string();
            let reason = error.lines().last().unwrap_or_default();
            format!("Invalid regex: {}", reason.trim_start_matches("error: "))
        })?;
        let is_regex = self.is_regex;
        Ok(Matcher { regex, is_regex })
    }
}

#[derive(Debug, Clone)]
pub struct Matcher {
    regex: Regex,
    is_regex: bool,
}

impl Matcher {
    pub fn into_regex(self) -> Regex {
        self.regex
    }

    /// 从前到后，互不重叠，都不为空。
    pub fn find<'t>(&'t self, text: &'t str) -> impl Iterator<Item = Match> + 't {
        let mut line = 0;
        let mut line_start = 0;
        let found = self.regex.find_iter(text);
        // `a*` 这样的正则在哪儿都能匹配上空串，没有东西可看，也没有东西可换。
        found.filter(|found| !found.is_empty()).map(move |found| {
            let skipped = &text[line_start..found.start()];
            if let Some(last_break) = skipped.rfind('\n') {
                line += skipped.matches('\n').count();
                line_start += last_break + 1;
            }
            Match {
                start: found.start(),
                end: found.end(),
                line,
                col: found.start() - line_start,
            }
        })
    }

    /// 这一处应该换成什么。正则里可以用 `$1` 引用分组。
    pub fn replacement(&self, text: &str, at: &Match, template: &str) -> String {
        let mut replacement = String::new();
        match self.regex.captures_at(text, at.start) {
            Some(groups) if self.is_regex => groups.expand(template, &mut replacement),
            _ => replacement.push_str(template),
        }
        replacement
    }
}

#[cfg(test)]
#[path = "../../tests/unit/models/text_search.rs"]
mod tests;
