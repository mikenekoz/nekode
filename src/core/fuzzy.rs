//! 模糊匹配：输入的字符按顺序出现在候选里就算匹配，连续的、在单词开头的分数更高。

const MATCH: i32 = 16;
const CONSECUTIVE: i32 = 8;
const WORD_START: i32 = 8;
const CAMEL_START: i32 = 7;
const GAP_START: i32 = 3;
const GAP_EXTENSION: i32 = 1;
/// 文件名里就能匹配上的，排在要靠目录名才匹配上的前面。
const FILE_NAME: i32 = 100;

const NONE: i32 = i32::MIN / 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: i32,
    /// 匹配上的字符在候选里的字节位置，从小到大。
    pub positions: Vec<usize>,
}

/// 空格把输入分成几个词，每个词都要匹配上，先后不限。不区分大小写。
pub fn fuzzy_match(query: &str, text: &str) -> Option<FuzzyMatch> {
    let mut total = FuzzyMatch::default();
    for word in query.split_whitespace() {
        total.add(match_word(word, text)?, 0);
    }
    Some(total)
}

/// 匹配用 `/` 分隔的路径。
pub fn fuzzy_match_path(query: &str, path: &str) -> Option<FuzzyMatch> {
    let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
    let mut total = FuzzyMatch::default();
    for word in query.split_whitespace() {
        let in_name = (!word.contains('/'))
            .then(|| match_word(word, &path[name_start..]))
            .flatten();
        match in_name {
            Some(found) => {
                total.add(found, name_start);
                total.score += FILE_NAME;
            }
            None => total.add(match_word(word, path)?, 0),
        }
    }
    Some(total)
}

impl FuzzyMatch {
    fn add(&mut self, other: Self, offset: usize) {
        self.score += other.score;
        let positions = other.positions.into_iter().map(|at| at + offset);
        self.positions.extend(positions);
        self.positions.sort_unstable();
        self.positions.dedup();
    }
}

fn same(a: char, b: char) -> bool {
    a.eq_ignore_ascii_case(&b)
}

/// 在这个位置开始一个词，读起来有多自然。
fn start_bonus(before: Option<char>, ch: char) -> i32 {
    match before {
        None => WORD_START + 2,
        Some(before) if !before.is_alphanumeric() => WORD_START,
        Some(before) if before.is_lowercase() && ch.is_uppercase() => CAMEL_START,
        _ => 0,
    }
}

fn match_word(word: &str, text: &str) -> Option<FuzzyMatch> {
    // 大部分候选在这里就能排除，不用分配内存。
    let mut rest = text.chars();
    if !word.chars().all(|ch| rest.any(|other| same(ch, other))) {
        return None;
    }

    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let width = chars.len();
    // `ends[j]` 是已处理的字符里最后一个落在第 j 格时的最高分，`came_from` 记它前一个落在哪。
    let mut ends = vec![NONE; width];
    let mut came_from: Vec<Vec<usize>> = Vec::new();
    for (i, wanted) in word.chars().enumerate() {
        let mut next = vec![NONE; width];
        let mut from = vec![0; width];
        // 前一个字符落在更靠左的地方（中间有空隙）时的最高分。
        let (mut gapped, mut gapped_from) = (NONE, 0);
        for (j, &(_, ch)) in chars.iter().enumerate() {
            if j >= 2 {
                gapped -= GAP_EXTENSION;
                if ends[j - 2] - GAP_START > gapped {
                    (gapped, gapped_from) = (ends[j - 2] - GAP_START, j - 2);
                }
            }
            if !same(wanted, ch) {
                continue;
            }
            let bonus = start_bonus(j.checked_sub(1).map(|b| chars[b].1), ch);
            if i == 0 {
                next[j] = MATCH + bonus;
                continue;
            }
            let adjacent = match j {
                0 => NONE,
                _ => ends[j - 1] + CONSECUTIVE.max(bonus),
            };
            let (best, previous) = if adjacent >= gapped + bonus {
                (adjacent, j.saturating_sub(1))
            } else {
                (gapped + bonus, gapped_from)
            };
            if best > NONE / 2 {
                next[j] = MATCH + best;
                from[j] = previous;
            }
        }
        ends = next;
        came_from.push(from);
    }

    let (mut at, &score) = ends
        .iter()
        .enumerate()
        .max_by_key(|(j, score)| (**score, std::cmp::Reverse(*j)))?;
    let mut positions = Vec::with_capacity(came_from.len());
    for from in came_from.iter().rev() {
        positions.push(chars[at].0);
        at = from[at];
    }
    positions.reverse();
    Some(FuzzyMatch { score, positions })
}

#[cfg(test)]
#[path = "../../tests/unit/core/fuzzy.rs"]
mod tests;
