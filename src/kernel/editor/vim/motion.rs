//! vim 的移动。光标停在字上，走法和 Neovim 一样。

use super::super::state::EditorTabState;
use super::super::viewport::ScreenRow;
use super::walk::{end_of_text, Walker};
use crate::core::edit::{Motion, Operator, ScreenPart};
use crate::core::grapheme::graphemes;
use crate::core::text_window::{cells, column_of};
use crate::models::Pos;

/// 移动是为了什么：同一个移动，落点会因此差一格。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Purpose {
    Move,
    /// 可视模式里可以停在行尾，把换行符也选上。
    Select,
    Operate(Operator),
}

/// 操作符会动到哪里。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Reach {
    /// 不含落点的那个字。
    Before,
    /// 同上，落点在行首时也不收回上一行。
    Exactly,
    /// 含落点的那个字。
    Through,
    /// 经过的每一行。
    Rows,
}

#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Landing {
    pub pos: Pos,
    pub goal_col: Option<usize>,
    pub reach: Reach,
}

impl Landing {
    fn new(pos: Pos, reach: Reach) -> Self {
        Self {
            pos,
            goal_col: None,
            reach,
        }
    }
}

impl EditorTabState {
    /// 最后一行。文件末尾的换行符后面那个空行不算，除非整个文件只有它。
    pub(in crate::kernel) fn last_row(&self) -> usize {
        self.buffer
            .rope()
            .char_to_line(end_of_text(self.buffer.rope()))
    }

    /// 第一个不是空白的字在第几列；整行都是空白时是最后一个字。
    pub(in crate::kernel) fn indent_col(&self, row: usize) -> usize {
        let line = self.buffer.line(row);
        let blanks = line.chars().take_while(|ch| matches!(ch, ' ' | '\t'));
        blanks.count().min(self.last_col(row))
    }

    /// 这一行最后一个字在第几列。
    pub(in crate::kernel) fn last_col(&self, row: usize) -> usize {
        self.buffer.line_grapheme_len(row).saturating_sub(1)
    }

    /// 上下移动时想停在哪一列。vim 模式按显示的宽度算，缩进用 Tab 时也能直上直下。
    pub(in super::super) fn goal_at(&self, pos: Pos) -> usize {
        let Some(tab_size) = self.vim.tab_size else {
            return pos.1;
        };
        let line = self.buffer.line(pos.0);
        // 光标停在 Tab 上时画在它的最右边。
        let on_tab = self.vim.on_char && graphemes(&line).nth(pos.1) == Some("\t");
        let column = column_of(&line, pos.1 + usize::from(on_tab), tab_size);
        column as usize - usize::from(on_tab)
    }

    /// `goal_col` 在 `row` 这一行是第几个字，太靠右就是行尾。
    pub(in super::super) fn col_at_goal(&self, row: usize, goal_col: usize) -> usize {
        let len = self.buffer.line_grapheme_len(row);
        let (Some(tab_size), Ok(goal_col)) = (self.vim.tab_size, u32::try_from(goal_col)) else {
            return goal_col.min(len);
        };
        let line = self.buffer.line(row);
        let mut cells = cells(&line, goal_col, tab_size);
        cells.next().map_or(len, |cell| cell.index)
    }

    fn col_near(&self, row: usize, goal_col: usize, purpose: Purpose) -> usize {
        let col = self.col_at_goal(row, goal_col);
        match purpose {
            Purpose::Select => col,
            _ => col.min(self.last_col(row)),
        }
    }

    /// 从 `from` 走 `count` 步到哪里；走不通时没有。只认识 vim 的移动。
    pub(in super::super) fn vim_landing(
        &self,
        from: Pos,
        motion: Motion,
        count: usize,
        goal_col: usize,
        purpose: Purpose,
    ) -> Option<Landing> {
        let (row, _) = from;
        let len = self.buffer.line_grapheme_len(row);
        let last_row = self.last_row().max(row);
        let operator = match purpose {
            Purpose::Operate(operator) => Some(operator),
            _ => None,
        };
        // 去某一行，停在想停的那一列。
        let on_row = |row: usize| Landing {
            pos: (row, self.col_near(row, goal_col, purpose)),
            goal_col: Some(goal_col),
            reach: Reach::Rows,
        };
        Some(match motion {
            Motion::Char { forward, wraps } => {
                let pos = self.step_chars(from, forward, wraps, count, purpose);
                if pos == from && operator.is_none() {
                    return None;
                }
                // 删掉行首前面的换行符，两行就接起来了。
                let joins = !forward
                    && pos.0 < row
                    && pos.1 == self.last_col(pos.0)
                    && matches!(operator, Some(Operator::Delete | Operator::Change));
                match joins {
                    true => {
                        let end = self.buffer.line_grapheme_len(pos.0);
                        Landing::new((pos.0, end), Reach::Exactly)
                    }
                    false => Landing::new(pos, Reach::Before),
                }
            }
            Motion::Row { forward } => on_row(self.rows_away(row, forward, count)?),
            Motion::RowStart { forward } => {
                let row = match count {
                    0 => row,
                    count => self.rows_away(row, forward, count)?,
                };
                Landing::new((row, self.indent_col(row)), Reach::Rows)
            }
            Motion::Word { forward, end, big } => {
                let start = self.buffer.pos_to_char(from);
                let mut walker = Walker::new(self.buffer.rope(), start, big);
                // `cw` 在一个词上时只改到词尾，不碰后面的空白。
                let to_end = operator == Some(Operator::Change) && !walker.is_blank();
                let reach = match (forward, end) {
                    (true, false) if to_end => {
                        walker.word_end(count, true, false);
                        Reach::Through
                    }
                    (true, false) => {
                        let moved = walker.next_word(count, operator.is_some());
                        if !moved && operator.is_none() && walker.at == start {
                            return None;
                        }
                        Reach::Before
                    }
                    (true, true) => {
                        walker.word_end(count, false, false);
                        Reach::Through
                    }
                    (false, false) => {
                        let whole = walker.previous_word(count, false);
                        if !whole && (operator.is_some() || walker.at == start) {
                            return None;
                        }
                        Reach::Before
                    }
                    (false, true) => {
                        let whole = walker.previous_word_end(count, false);
                        if !whole && (operator.is_some() || walker.at == start) {
                            return None;
                        }
                        Reach::Through
                    }
                };
                // 走到行尾时退回最后一个字上；给操作符用时照样算到行尾。
                let at_end = walker.is_line_end() && !walker.is_line_start();
                let pos = self.buffer.char_to_pos(walker.at);
                match at_end && purpose == Purpose::Move {
                    true => Landing::new((pos.0, self.last_col(pos.0)), reach),
                    false => Landing::new(pos, if at_end { Reach::Before } else { reach }),
                }
            }
            Motion::LineStart => Landing::new((row, 0), Reach::Before),
            Motion::Indent => Landing::new((row, self.indent_col(row)), Reach::Before),
            Motion::LineLast => {
                let row = match count {
                    0 | 1 => row,
                    _ => self.rows_away(row, true, count - 1)?,
                };
                Landing {
                    pos: (row, self.col_near(row, usize::MAX, purpose)),
                    goal_col: Some(usize::MAX),
                    reach: Reach::Through,
                }
            }
            Motion::TextLast => {
                let row = match count {
                    0 | 1 => row,
                    _ => self.rows_away(row, true, count - 1)?,
                };
                let line = self.buffer.line(row);
                let text = line.trim_end_matches([' ', '\t']);
                let end = self.buffer.rope().line_to_char(row) + text.chars().count();
                let col = self.buffer.char_to_pos(end).1.saturating_sub(1);
                Landing {
                    goal_col: operator.map(|_| usize::MAX),
                    ..Landing::new((row, col), Reach::Through)
                }
            }
            Motion::Column => {
                let goal_col = count.saturating_sub(1);
                Landing {
                    goal_col: Some(goal_col),
                    ..Landing::new((row, self.col_near(row, goal_col, purpose)), Reach::Before)
                }
            }
            Motion::Line(line) => {
                let line = line.map_or(last_row, |line| line.saturating_sub(1));
                on_row(self.shown_row(line.min(last_row)))
            }
            Motion::Percent(percent) => {
                let rows = last_row + 1;
                let line = (percent.min(100) * rows).div_ceil(100).max(1);
                on_row(self.shown_row(line - 1))
            }
            Motion::Paragraph { forward } => self.paragraph(row, forward, count)?,
            Motion::Find {
                ch,
                forward,
                till,
                again,
            } => {
                let start = self.buffer.pos_to_char(from);
                let rope = self.buffer.rope();
                let line_start = rope.line_to_char(row);
                let line_end = self.buffer.pos_to_char((row, len));
                let skip = usize::from(again && till && count <= 1);
                let nth = count.saturating_sub(1);
                let found = match forward {
                    true => {
                        let from = (start + 1 + skip).min(line_end);
                        let mut chars = rope.slice(from..line_end).chars().enumerate();
                        let found = chars.by_ref().filter(|(_, c)| *c == ch).nth(nth)?;
                        from + found.0
                    }
                    false => {
                        let from = start.saturating_sub(skip).max(line_start);
                        let before = rope.slice(line_start..from);
                        let chars = before.chars_at(before.len_chars()).reversed();
                        let found = chars.enumerate().filter(|(_, c)| *c == ch).nth(nth)?;
                        from - 1 - found.0
                    }
                };
                let (row, col) = self.buffer.char_to_pos(found);
                let col = match (till, forward) {
                    (false, _) => col,
                    (true, true) => col - 1,
                    (true, false) => col + 1,
                };
                let reach = if forward {
                    Reach::Through
                } else {
                    Reach::Before
                };
                Landing::new((row, col), reach)
            }
            Motion::Bracket => {
                let start = self.buffer.pos_to_char(from);
                let end = self.buffer.pos_to_char((row, len));
                let text = self.buffer.rope().slice(start..end);
                let bracket = text.chars().position(|ch| "()[]{}".contains(ch))?;
                let other = self.matching_offset(start + bracket)?;
                Landing::new(self.buffer.char_to_pos(other), Reach::Through)
            }
            Motion::Screen(part) => {
                let rows = self.screen_rows(&self.viewport);
                let lines = rows
                    .iter()
                    .filter(|row| row.is_text() && row.line <= last_row);
                let lines: Vec<usize> = lines.map(|row| row.line).collect();
                let last = lines.len().checked_sub(1)?;
                let index = match part {
                    ScreenPart::Top => (count - 1).min(last),
                    ScreenPart::Middle => last / 2,
                    ScreenPart::Bottom => last.saturating_sub(count - 1),
                };
                on_row(lines[index])
            }
            Motion::Mark { name, by_line } => {
                let (row, col) = self.buffer.char_to_pos(self.mark(name)?);
                match by_line {
                    true => Landing::new((row, self.indent_col(row)), Reach::Rows),
                    false => Landing::new((row, col), Reach::Before),
                }
            }
            Motion::Offset(offset) => Landing::new(self.buffer.char_to_pos(offset), Reach::Before),
            _ => return None,
        })
    }

    /// 走 `count` 行，跳过折叠起来的，不够就走到头；一行也走不了时没有。
    fn rows_away(&self, row: usize, forward: bool, count: usize) -> Option<usize> {
        let last_row = self.last_row();
        let step = |row: &usize| match forward {
            true => self.next_visible_row_after(*row).filter(|r| *r <= last_row),
            false => self.prev_visible_row_before(*row),
        };
        let walked = std::iter::successors(Some(row), step).take(count.saturating_add(1));
        walked.last().filter(|to| *to != row)
    }

    /// 折叠起来看不见时，换成它上面看得见的那一行。
    fn shown_row(&self, row: usize) -> usize {
        self.prev_visible_row_at_or_before(row).unwrap_or(row)
    }

    fn step_chars(
        &self,
        from: Pos,
        forward: bool,
        wraps: bool,
        count: usize,
        purpose: Purpose,
    ) -> Pos {
        let (mut row, mut col) = from;
        let mut left = count;
        loop {
            let last = match purpose {
                Purpose::Move => self.last_col(row),
                _ => self.buffer.line_grapheme_len(row),
            };
            let step = match forward {
                true => left.min(last.saturating_sub(col)),
                false => left.min(col),
            };
            col = if forward { col + step } else { col - step };
            left -= step;
            if left == 0 || !wraps {
                return (row, col);
            }
            let Some(next) = self.rows_away(row, forward, 1) else {
                return (row, col);
            };
            row = next;
            col = if forward { 0 } else { self.last_col(row) };
            left -= 1;
        }
    }

    /// `{` `}`：下一个（上一个）空行。
    fn paragraph(&self, row: usize, forward: bool, count: usize) -> Option<Landing> {
        let last_row = self.last_row();
        let is_empty = |row: usize| self.buffer.line_grapheme_len(row) == 0;
        let mut row = row.min(last_row);
        for left in (0..count).rev() {
            let mut in_text = false;
            let mut first = true;
            loop {
                in_text |= !is_empty(row);
                if !first && in_text && is_empty(row) {
                    break;
                }
                first = false;
                let next = match forward {
                    true => (row < last_row).then_some(row + 1),
                    false => row.checked_sub(1),
                };
                match next {
                    Some(next) => row = next,
                    None if left > 0 => return None,
                    None => break,
                }
            }
        }
        Some(match forward && row == last_row && !is_empty(row) {
            true => Landing::new((row, self.last_col(row)), Reach::Through),
            false => Landing::new((row, 0), Reach::Before),
        })
    }

    /// 屏幕往上（往下）滚，把光标所在的行放到指定的位置。
    pub(super) fn reveal(&mut self, part: ScreenPart) -> bool {
        let rows = self.viewport.height.max(1) as isize - 1;
        let above = match part {
            ScreenPart::Top => 0,
            ScreenPart::Middle => rows / 2,
            ScreenPart::Bottom => rows,
        };
        let row = ScreenRow::text(self.buffer.cursor().0);
        let top = self.row_at(row, -above);
        let moved = top != self.viewport.top();
        self.viewport.scroll_to(top);
        moved
    }
}
