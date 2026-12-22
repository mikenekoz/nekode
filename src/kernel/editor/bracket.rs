//! 括号配对查找：光标贴着某个括号时，定位它和它的配对括号，供渲染层高亮。
//!
//! 只配对可嵌套的 `()` `[]` `{}`；引号一类 open==close 的定界符不参与（无法靠深度
//! 计数配对）。尖括号 `<>` 故意不纳入——多数语言里它是比较运算符，配对会误判。

use super::state::EditorTabState;

/// 可嵌套括号对（开, 闭）。
const BRACKETS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// 单次配对扫描的字符上限。未配对的括号在大文件里会一路扫到头，设上限把热路径
/// 成本压成常数；超过即放弃高亮（屏幕外的配对本来也看不到）。
const MAX_SCAN: usize = 20_000;

impl EditorTabState {
    /// 光标贴着的括号与其配对括号的 `(row, grapheme_col)` 位置。
    ///
    /// 先看光标所在格的字符，不是括号再看左邻一格——这样「导航到括号上」和「刚敲完
    /// 闭括号、光标已移到其右侧」两种情形都能高亮。两者都不是括号则返回 `None`。
    pub fn matching_bracket(&self) -> Option<[(usize, usize); 2]> {
        let cursor = self.buffer.pos_to_char(self.buffer.cursor());
        let mut candidates = [Some(cursor), cursor.checked_sub(1)].into_iter().flatten();
        let (bracket, other) =
            candidates.find_map(|at| Some((at, self.scan_matching(at, MAX_SCAN)?)))?;
        Some([
            self.buffer.char_to_pos(bracket),
            self.buffer.char_to_pos(other),
        ])
    }

    /// 和 `from` 处的括号配对的另一半，多远都找。括号自己在字符串里时，只在它附近按层数配。
    pub(super) fn matching_offset(&self, from: usize) -> Option<usize> {
        let rope = self.buffer.rope();
        let matching = self.scan_matching(from, usize::MAX);
        matching.or_else(|| {
            let bracket = rope.get_char(from)?;
            let (open, close) = BRACKETS
                .into_iter()
                .find(|&(open, close)| bracket == open || bracket == close)?;
            let forward = bracket == open;
            let mut chars = rope.chars_at(if forward { from } else { from + 1 });
            if !forward {
                chars.reverse();
            }
            let mut depth = 0usize;
            for (step, ch) in chars.take(MAX_SCAN).enumerate() {
                if ch == bracket {
                    depth += 1;
                } else if ch == open || ch == close {
                    depth -= 1;
                }
                if depth == 0 {
                    return Some(if forward { from + step } else { from - step });
                }
            }
            None
        })
    }

    /// 从 `from` 处的括号出发，按嵌套深度找配对的另一半，返回它的字符偏移。
    /// 开括号往后找，闭括号往前找；字符串和注释里的括号不算。
    fn scan_matching(&self, from: usize, limit: usize) -> Option<usize> {
        let rope = self.buffer.rope();
        let bracket = rope.get_char(from)?;
        let (open, close) = BRACKETS
            .into_iter()
            .find(|&(open, close)| bracket == open || bracket == close)?;
        let forward = bracket == open;

        let mut literals = self.literals();
        let mut chars = rope.chars_at(if forward { from } else { from + 1 });
        if !forward {
            chars.reverse();
        }
        let mut depth = 0usize;
        for (step, ch) in chars.take(limit).enumerate() {
            if ch != open && ch != close {
                continue;
            }
            let at = if forward { from + step } else { from - step };
            if literals.contains(rope.char_to_byte(at)) {
                // 光标处的括号自己就在字符串或注释里。
                if step == 0 {
                    return None;
                }
            } else if ch == bracket {
                depth += 1;
            } else {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
        }
        None
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/bracket.rs"]
mod tests;
