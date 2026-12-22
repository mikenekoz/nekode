//! 操作符：先算出要动哪一段，再对它做一件事。

use super::super::edit::CursorEdit;
use super::super::lines::covered;
use super::super::state::EditorTabState;
use super::motion::{Purpose, Reach};
use super::object::Extent;
use super::register::{Clip, Taken};
use crate::core::edit::{Edit, Motion, Object, Operator, Target};
use crate::kernel::services::ports::EditorConfig;
use crate::models::{Cursor, Granularity, Pos, Selection};
use std::ops::{Range, RangeInclusive};

/// 要动的一段。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Span {
    Text(Range<usize>),
    Rows(RangeInclusive<usize>),
}

#[derive(Debug, Clone)]
struct Area {
    span: Span,
    /// 做完之后光标在哪里，除非操作符另有规矩。
    caret: Pos,
    /// 删掉整行或改完缩进之后停在哪一列；没有就停在第一个字上。
    goal_col: Option<usize>,
}

impl EditorTabState {
    /// 执行一次编辑。移动不了、找不到对象时什么都不做，返回 `None`；
    /// 否则返回删掉或复制的内容。
    pub(super) fn operate_vim(
        &mut self,
        edit: &Edit,
        config: &EditorConfig,
    ) -> Option<Option<(Clip, Taken)>> {
        let tab_size = config.tab_size;
        let cursors = self.cursors();
        let areas = cursors.iter().map(|cursor| self.area(cursor, edit));
        let areas: Vec<Option<Area>> = areas.collect();
        if areas.iter().all(Option::is_none) {
            return None;
        }
        // 有的光标做不了，就留在原处。
        let areas = areas.into_iter().zip(&cursors).map(|(area, cursor)| {
            let at = self.buffer.pos_to_char(cursor.pos);
            area.unwrap_or(Area {
                span: Span::Text(at..at),
                caret: cursor.pos,
                goal_col: None,
            })
        });
        let mut areas = self.merge_same_carets(areas.collect());
        if matches!(
            edit.operator,
            Operator::Delete | Operator::Change | Operator::Surround(_)
        ) {
            areas = self.merge_overlapping(areas);
        }

        let clip = matches!(
            edit.operator,
            Operator::Delete | Operator::Change | Operator::Yank
        )
        .then(|| self.clip_of(&areas));
        // 撤销之后光标回到动手的地方，而不是按键的地方。
        self.place_carets(&areas);
        match edit.operator {
            Operator::Yank => {}
            Operator::Delete => {
                let edits = areas.iter().map(|area| match &area.span {
                    Span::Text(range) => CursorEdit::replace(range.clone(), ""),
                    Span::Rows(rows) => CursorEdit::replace(self.whole_rows(rows.clone()), ""),
                });
                let edits = edits.collect();
                self.commit_cursor_edits(edits, tab_size);
                if areas.iter().all(|area| matches!(area.span, Span::Rows(_))) {
                    self.settle(&areas);
                }
            }
            Operator::Change => {
                let edits = areas.iter().map(|area| match &area.span {
                    Span::Text(range) => CursorEdit::replace(range.clone(), ""),
                    // 留下第一行的缩进，接着在那里打字。
                    Span::Rows(rows) => {
                        let mut range = self.rows_content(rows);
                        if config.auto_indent {
                            range.start = self.indent_end(*rows.start());
                        }
                        CursorEdit::replace(range, "")
                    }
                });
                let edits = edits.collect();
                self.commit_cursor_edits(edits, tab_size);
            }
            Operator::Indent => {
                let levels = self.levels(edit);
                self.indent_rows(&self.rows_in(&areas), levels, tab_size);
                self.place_carets(&areas);
                self.settle(&areas);
            }
            Operator::Outdent => {
                let levels = self.levels(edit);
                self.outdent_rows(&self.rows_in(&areas), levels, tab_size);
                self.place_carets(&areas);
                self.settle(&areas);
            }
            Operator::Comment => {
                self.toggle_comment(&self.rows_in(&areas), tab_size);
                self.place_carets(&areas);
            }
            Operator::Uppercase | Operator::Lowercase | Operator::ToggleCase => {
                let ranges = areas.iter().map(|area| self.span_range(&area.span));
                let edits = apart(ranges.collect()).into_iter().map(|range| {
                    let text = self.buffer.rope().slice(range.clone()).to_string();
                    CursorEdit::replace(range, recase(&text, edit.operator))
                });
                let edits = edits.collect();
                self.commit_cursor_edits(edits, tab_size);
                self.place_carets(&areas);
            }
            Operator::Surround(with) => {
                let edits = areas.iter().map(|area| self.surrounded(area, edit, with));
                let edits = edits.collect();
                self.commit_cursor_edits(edits, tab_size);
            }
            // 要问语言服务器，不在这里做。
            Operator::Format => return None,
        }
        let taken = match edit.operator {
            Operator::Yank => Taken::Yanked,
            _ => Taken::Deleted,
        };
        let clip = clip.filter(|clip| taken == Taken::Yanked || !clip.text().is_empty());
        Some(clip.map(|clip| (clip, taken)))
    }

    /// 碰到的每一行，从上到下。
    fn rows_in(&self, areas: &[Area]) -> Vec<usize> {
        let mut rows: Vec<usize> = areas.iter().flat_map(|a| self.rows_of(&a.span)).collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// 选中内容时，次数说的是缩进几级。
    fn levels(&self, edit: &Edit) -> usize {
        match edit.target {
            Target::Selection | Target::SelectedRows => edit.count,
            _ => 1,
        }
    }

    /// 这次编辑碰到的行，从上到下；给格式化用。
    pub(super) fn rows_touched(&self, edit: &Edit) -> Option<RangeInclusive<usize>> {
        let areas = self.cursors();
        let areas = areas.iter().filter_map(|cursor| self.area(cursor, edit));
        let rows = areas.map(|area| self.rows_of(&area.span));
        rows.reduce(|a, b| *a.start().min(b.start())..=*a.end().max(b.end()))
    }

    /// 换成 `.` 能重复的说法：选区没了，就用同样大小的一段。
    pub(super) fn repeatable(&self, edit: &Edit) -> Edit {
        let cursor = self.cursors().swap_remove(0);
        let rows = covered(&cursor);
        let by_rows = Edit {
            target: Target::Rows,
            count: rows.count(),
            ..*edit
        };
        let Some(selection) = cursor.selection.as_ref() else {
            return *edit;
        };
        match edit.target {
            Target::SelectedRows => by_rows,
            Target::Selection if selection.granularity() == Granularity::Row => by_rows,
            Target::Selection => {
                let (start, end) = selection.range();
                let rows = end.0 - start.0;
                let cols = if rows == 0 { end.1 - start.1 } else { end.1 };
                Edit {
                    target: Target::Extent { rows, cols },
                    ..*edit
                }
            }
            _ => *edit,
        }
    }

    fn area(&self, cursor: &Cursor, edit: &Edit) -> Option<Area> {
        let from = cursor.pos;
        let at = self.buffer.pos_to_char(from);
        let goal_col = cursor.goal_col.unwrap_or_else(|| self.goal_at(from));
        let keeps_col = Some(goal_col);
        match edit.target {
            Target::Selection => {
                let selection = cursor.selected()?;
                let (start, end) = selection.range();
                if selection.granularity() == Granularity::Row {
                    return Some(Area {
                        span: Span::Rows(covered(cursor)),
                        caret: first_of(cursor),
                        goal_col: keeps_col,
                    });
                }
                // 文件最后那个换行符删不掉。
                let end = match end.0 > self.last_row() {
                    true => self.line_end(self.last_row()),
                    false => self.buffer.pos_to_char(end),
                };
                Some(Area {
                    span: Span::Text(self.buffer.pos_to_char(start)..end),
                    caret: start,
                    goal_col: keeps_col,
                })
            }
            Target::SelectedRows => {
                let rows = covered(cursor);
                let upwards = from.0 < cursor.selection.as_ref().map_or(from, |s| s.origin()).0;
                Some(Area {
                    caret: if upwards { from } else { (*rows.start(), 0) },
                    span: Span::Rows(rows),
                    goal_col: keeps_col,
                })
            }
            Target::Rows => {
                let last_row = self.last_row();
                let row = from.0.min(last_row);
                let has_nothing = self.buffer.len_chars() == 0;
                if has_nothing && edit.operator == Operator::Delete
                    || edit.count > 1 && row == last_row
                {
                    return None;
                }
                let last = row.saturating_add(edit.count - 1).min(last_row);
                let recases = matches!(
                    edit.operator,
                    Operator::Uppercase | Operator::Lowercase | Operator::ToggleCase
                );
                let caret = match recases {
                    true => from.min((last, self.indent_col(last))),
                    false => from,
                };
                Some(Area {
                    span: Span::Rows(self.with_folded(row..=last)),
                    caret,
                    goal_col: keeps_col,
                })
            }
            Target::Extent { rows, cols } => {
                let end = match rows {
                    0 => (from.0, from.1 + cols),
                    _ => ((from.0 + rows).min(self.last_row()), cols),
                };
                let end = self.buffer.pos_to_char(end);
                Some(Area {
                    span: Span::Text(at..end.max(at)),
                    caret: from,
                    goal_col: keeps_col,
                })
            }
            Target::Object { object, around } => {
                self.object_area(at, goal_col, object, around, edit)
            }
            Target::Motion(motion) => self.motion_area(from, goal_col, motion, edit),
            Target::Line | Target::RestOfLine | Target::Backspace => None,
        }
    }

    fn object_area(
        &self,
        at: usize,
        goal_col: usize,
        object: Object,
        around: bool,
        edit: &Edit,
    ) -> Option<Area> {
        let mut pulled_back = false;
        let span = match self.object_at(at, object, around, edit.count.max(1))? {
            Extent::Text(range) => Span::Text(range),
            Extent::Rows(rows) => Span::Rows(rows),
            Extent::Until(start, end, reach) => {
                let (span, pulled) = self.text_span(start, end, reach, edit.operator);
                pulled_back = pulled;
                span
            }
        };
        let caret = match &span {
            Span::Text(range) => self.buffer.char_to_pos(range.start),
            Span::Rows(rows) => (*rows.start(), 0),
        };
        Some(Area {
            span,
            caret,
            goal_col: (!pulled_back || edit.operator != Operator::Delete).then_some(goal_col),
        })
    }

    fn motion_area(&self, from: Pos, goal_col: usize, motion: Motion, edit: &Edit) -> Option<Area> {
        let purpose = Purpose::Operate(edit.operator);
        let landing = self.vim_landing(from, motion, edit.count, goal_col, purpose)?;
        let (start, end) = (from.min(landing.pos), from.max(landing.pos));
        if landing.reach == Reach::Rows {
            return Some(Area {
                span: Span::Rows(self.with_folded(start.0..=end.0)),
                caret: start,
                goal_col: Some(goal_col),
            });
        }
        let offset = |pos| self.buffer.pos_to_char(pos);
        let (span, pulled_back) =
            self.text_span(offset(start), offset(end), landing.reach, edit.operator);
        // 改缩进时不管收没收回，都停在原来那一列。
        let goal_col = match edit.operator {
            Operator::Delete => (!pulled_back).then_some(goal_col),
            _ => landing.goal_col.or(Some(goal_col)),
        };
        Some(Area {
            span,
            caret: start,
            goal_col,
        })
    }

    /// 从 `start` 到 `end`。终点落在行首时收回上一行末尾，第二个返回值说有没有收回；
    /// 刚好盖住几整行时就当作整行。
    fn text_span(
        &self,
        start: usize,
        end: usize,
        reach: Reach,
        operator: Operator,
    ) -> (Span, bool) {
        let (first, _) = self.buffer.char_to_pos(start);
        let (mut last, col) = self.buffer.char_to_pos(end);
        let starts_line = start <= self.indent_end(first);
        let mut end = match reach {
            Reach::Through if col < self.buffer.line_grapheme_len(last) => {
                self.buffer.pos_to_char((last, col + 1))
            }
            _ => end,
        };
        let pulled_back = reach == Reach::Before && col == 0 && last > first;
        if pulled_back {
            last -= 1;
            if starts_line {
                return (Span::Rows(first..=last), true);
            }
            end = self.line_end(last);
        }
        if operator == Operator::Delete && last > first && starts_line {
            let rest = self.buffer.rope().slice(end..self.line_end(last).max(end));
            if rest.chars().all(|ch| matches!(ch, ' ' | '\t')) {
                return (Span::Rows(first..=last), pulled_back);
            }
        }
        (Span::Text(start..end), pulled_back)
    }

    /// 最后一行折叠着时，连同折进去的那些行。
    fn with_folded(&self, rows: RangeInclusive<usize>) -> RangeInclusive<usize> {
        let (first, last) = rows.into_inner();
        let next = self.next_visible_row_after(last);
        let last_row = self.last_row();
        first
            ..=next
                .map_or(last_row, |next| next - 1)
                .clamp(last, last_row.max(last))
    }

    /// 一行内容末尾的偏移，换行符之前。
    pub(in crate::kernel) fn line_end(&self, row: usize) -> usize {
        self.buffer.rope().line_to_char(row) + self.buffer.line(row).chars().count()
    }

    /// 一行缩进末尾的偏移。
    pub(super) fn indent_end(&self, row: usize) -> usize {
        let line = self.buffer.line(row);
        let blanks = line.chars().take_while(|ch| matches!(ch, ' ' | '\t'));
        self.buffer.rope().line_to_char(row) + blanks.count()
    }

    /// 这几行的内容，不含最后的换行符。
    pub(in crate::kernel) fn rows_content(&self, rows: &RangeInclusive<usize>) -> Range<usize> {
        self.buffer.rope().line_to_char(*rows.start())..self.line_end(*rows.end())
    }

    /// 删掉这几行要删的范围，连同一个换行符；文件末尾没有换行符时删前面那个。
    pub(in crate::kernel) fn whole_rows(&self, rows: RangeInclusive<usize>) -> Range<usize> {
        let rope = self.buffer.rope();
        let (first, last) = rows.into_inner();
        if last + 1 < rope.len_lines() {
            return rope.line_to_char(first)..rope.line_to_char(last + 1);
        }
        let start = match first {
            0 => 0,
            first => self.line_end(first - 1),
        };
        start..rope.len_chars()
    }

    fn span_range(&self, span: &Span) -> Range<usize> {
        match span {
            Span::Text(range) => range.clone(),
            Span::Rows(rows) => self.rows_content(rows),
        }
    }

    fn rows_of(&self, span: &Span) -> RangeInclusive<usize> {
        match span {
            Span::Text(range) => {
                let last = range.end.max(range.start + 1) - 1;
                self.buffer.char_to_pos(range.start).0..=self.buffer.char_to_pos(last).0
            }
            Span::Rows(rows) => rows.clone(),
        }
    }

    fn clip_of(&self, areas: &[Area]) -> Clip {
        let mut spans: Vec<&Span> = areas.iter().map(|area| &area.span).collect();
        spans.sort_by_key(|span| self.span_range(span).start);
        spans.dedup();
        let by_line = spans.iter().all(|span| matches!(span, Span::Rows(_)));
        let pieces = spans.into_iter().map(|span| {
            let text = self.buffer.rope().slice(self.span_range(span)).to_string();
            let text = text.replace("\r\n", "\n");
            if by_line {
                text + "\n"
            } else {
                text
            }
        });
        Clip {
            pieces: pieces.collect(),
            by_line,
        }
    }

    /// 把 `overlaps` 说重叠的并成一个。主光标的仍排在第一，其余从前到后。
    fn merge_areas(
        &self,
        areas: Vec<Area>,
        start: impl Fn(&Area) -> Pos,
        overlaps: impl Fn(&Area, &Area) -> bool,
    ) -> Vec<Area> {
        let areas = areas.into_iter().enumerate();
        let mut areas: Vec<(bool, Area)> = areas.map(|(at, area)| (at == 0, area)).collect();
        areas.sort_by_key(|(_, area)| start(area));
        let mut merged: Vec<(bool, Area)> = Vec::with_capacity(areas.len());
        for (is_primary, area) in areas {
            let last = merged.pop_if(|(_, last)| overlaps(last, &area));
            merged.push(match last {
                Some((had_primary, last)) => {
                    let goal_col = if is_primary {
                        area.goal_col
                    } else {
                        last.goal_col
                    };
                    let joined = Area {
                        span: self.span_over(&last.span, &area.span),
                        caret: last.caret.min(area.caret),
                        goal_col,
                    };
                    (had_primary || is_primary, joined)
                }
                None => (is_primary, area),
            });
        }
        merged.sort_by_key(|(is_primary, _)| !is_primary);
        merged.into_iter().map(|(_, area)| area).collect()
    }

    /// 做完之后会停在同一处的光标算一个。比如同一行上有两个光标时按 `d0`。
    fn merge_same_carets(&self, areas: Vec<Area>) -> Vec<Area> {
        let caret = |area: &Area| self.caret_on_text(area.caret);
        self.merge_areas(areas, caret, |a, b| caret(a) == caret(b))
    }

    /// 要动的地方有重叠的算一个，免得同一段动两次。
    fn merge_overlapping(&self, areas: Vec<Area>) -> Vec<Area> {
        let start = |area: &Area| self.buffer.char_to_pos(self.span_range(&area.span).start);
        self.merge_areas(areas, start, |a, b| match (&a.span, &b.span) {
            (Span::Rows(a), Span::Rows(b)) => b.start() <= a.end(),
            (a, b) => {
                let (a, b) = (self.span_range(a), self.span_range(b));
                b.start < a.end || a.start == b.start
            }
        })
    }

    /// 盖住两段的一段。
    fn span_over(&self, a: &Span, b: &Span) -> Span {
        if let (Span::Rows(a), Span::Rows(b)) = (a, b) {
            return Span::Rows(*a.start().min(b.start())..=*a.end().max(b.end()));
        }
        let (x, y) = (self.span_range(a), self.span_range(b));
        let range = x.start.min(y.start)..x.end.max(y.end);
        let by_rows = [(a, x), (b, y)].into_iter().find_map(|(span, covered)| {
            (matches!(span, Span::Rows(_)) && covered == range).then(|| span.clone())
        });
        by_rows.unwrap_or(Span::Text(range))
    }

    fn caret_on_text(&self, (row, col): Pos) -> Pos {
        let row = row.min(self.buffer.len_lines() - 1);
        (row, col.min(self.last_col(row)))
    }

    fn place_carets(&mut self, areas: &[Area]) {
        let carets = areas.iter().map(|area| self.caret_on_text(area.caret));
        let carets = carets.map(Cursor::at).collect();
        self.set_cursors(carets);
    }

    /// 动过整行之后，光标停在原来那一列；那一行没了就是最后一行。
    fn settle(&mut self, areas: &[Area]) {
        let last_row = self.last_row();
        let carets = self.cursors().into_iter().zip(areas).map(|(cursor, area)| {
            let row = cursor.pos.0.min(last_row);
            let col = match area.goal_col {
                Some(goal_col) => self.col_at_goal(row, goal_col).min(self.last_col(row)),
                None => self.indent_col(row),
            };
            Cursor::at((row, col))
        });
        let carets = carets.collect();
        self.set_cursors(carets);
    }

    fn surrounded(&self, area: &Area, edit: &Edit, with: char) -> CursorEdit {
        let (open, close) = surrounding(with);
        let rope = self.buffer.rope();
        let mut range = self.span_range(&area.span);
        let by_block = matches!(area.span, Span::Rows(_)) && edit.target != Target::Rows;
        if by_block {
            let line_break = self.buffer.line_break();
            let (row, _) = self.buffer.char_to_pos(range.start);
            let indent = rope.slice(range.start..self.indent_end(row)).to_string();
            let unit = self.indent_unit().text();
            let lines = rope.slice(range.clone()).to_string();
            let lines = lines.split('\n').map(|line| match line.trim().is_empty() {
                true => line.to_string(),
                false => format!("{unit}{line}"),
            });
            let lines: Vec<String> = lines.collect();
            let lines = lines.join("\n");
            let (open, close) = (open.trim_end(), close.trim_start());
            let text = format!("{indent}{open}{line_break}{lines}{line_break}{indent}{close}");
            let caret = indent.chars().count();
            return CursorEdit {
                range,
                inserted: text,
                selected: caret..caret,
            };
        }
        if let Span::Rows(rows) = &area.span {
            range.start = self.indent_end(*rows.start()).min(range.end);
        }
        let text = rope.slice(range.clone()).to_string();
        let trimmed = text.trim_end();
        range.end = range.start + trimmed.chars().count();
        CursorEdit {
            range,
            inserted: format!("{open}{trimmed}{close}"),
            selected: 0..0,
        }
    }

    /// 光标外面那一对括号或引号各占哪里。
    fn surrounding_pair(&self, at: usize, mark: char) -> Option<(Range<usize>, Range<usize>)> {
        let open = match mark {
            '(' | ')' | 'b' => '(',
            '{' | '}' | 'B' => '{',
            '[' | ']' | 'r' => '[',
            '<' | '>' | 'a' => '<',
            _ => {
                let row = self.buffer.rope().char_to_line(at);
                let range = self.object_at(at, Object::Quote(mark), false, 1)?;
                let Extent::Text(range) = range else {
                    return None;
                };
                debug_assert_eq!(self.buffer.rope().char_to_line(range.start), row);
                return Some((range.start - 1..range.start, range.end..range.end + 1));
            }
        };
        let (start, end) = self.enclosing(at, open, 1)?;
        // 写左括号时连里面紧挨着的空格一起去掉。
        let inner = start + 1..end;
        let mut pad = (0, 0);
        if mark == open {
            let text = self.buffer.rope().slice(inner.clone());
            let blank = |ch: &char| matches!(ch, ' ' | '\t');
            pad.0 = text.chars().take_while(blank).count();
            let after = text.chars_at(text.len_chars()).reversed();
            pad.1 = after.take_while(blank).count().min(inner.len() - pad.0);
        }
        Some((start..inner.start + pad.0, end - pad.1..end + 1))
    }

    /// `ds` 和 `cs`：去掉光标外面那一对，或者换成别的。
    pub(super) fn resurround(&mut self, from: char, to: Option<char>, tab_size: u8) -> bool {
        let at = self.buffer.pos_to_char(self.buffer.cursor());
        let Some((open, close)) = self.surrounding_pair(at, from) else {
            return false;
        };
        let (new_open, new_close) = to.map(surrounding).unwrap_or_default();
        let caret = self.buffer.char_to_pos(open.start);
        self.replace_ranges(vec![(open, new_open), (close, new_close)], tab_size);
        self.set_cursors(vec![Cursor::at(caret)]);
        true
    }

    /// `p` `P`。一个光标一段，段数和光标数不同时每个光标都贴全部。
    pub(super) fn put(
        &mut self,
        clip: &Clip,
        before: bool,
        count: usize,
        after: bool,
        tab_size: u8,
    ) {
        let cursors = self.cursors();
        let mut order: Vec<usize> = (0..cursors.len()).collect();
        order.sort_by_key(|index| cursors[*index].pos);
        let one_each = clip.pieces.len() == cursors.len();
        let whole = clip.text();
        let line_break = self.buffer.line_break();
        let mut edits: Vec<(usize, CursorEdit)> = order
            .iter()
            .enumerate()
            .map(|(nth, &index)| {
                let text = match one_each {
                    true => &clip.pieces[nth],
                    false => &whole,
                };
                let text = text.replace('\n', line_break).repeat(count);
                let edit = self.put_at(&cursors[index], text, clip.by_line, before, after);
                (index, edit)
            })
            .collect();
        edits.sort_by_key(|(index, _)| *index);
        let edits = edits.into_iter().map(|(_, edit)| edit).collect();
        self.commit_cursor_edits(edits, tab_size);
        let last_row = self.last_row();
        if after && self.buffer.cursor().0 > last_row {
            self.set_cursors(vec![Cursor::at((last_row, 0))]);
        }
    }

    fn put_at(
        &self,
        cursor: &Cursor,
        text: String,
        by_line: bool,
        before: bool,
        after: bool,
    ) -> CursorEdit {
        let line_break = self.buffer.line_break();
        let breaks = line_break.chars().count();
        let len = text.chars().count();
        // 整行贴上时停在第一行的第一个字上。
        let indent = text
            .chars()
            .take_while(|ch| matches!(ch, ' ' | '\t'))
            .count();
        let caret_in = |lead: usize| match (by_line, after) {
            (true, false) => lead + indent,
            (_, true) => lead + len,
            (false, false) if text.contains('\n') => lead,
            (false, false) => lead + len.saturating_sub(1),
        };
        let edit = |range, inserted, caret: usize| CursorEdit {
            range,
            inserted,
            selected: caret..caret,
        };
        if let Some(selection) = cursor.selected() {
            let (start, end) = selection.range();
            let rows = selection.granularity() == Granularity::Row;
            if rows {
                let range = self.whole_rows(covered(cursor));
                // 删的是前面那个换行符时，换行符要补在前面。
                let at_end = range.end == self.buffer.len_chars()
                    && self.buffer.rope().get_char(range.end.wrapping_sub(1)) != Some('\n');
                let body = text.strip_suffix(line_break).filter(|_| by_line);
                let body = body.unwrap_or(&text);
                return match at_end && range.start > 0 {
                    true => {
                        let inserted = format!("{line_break}{body}");
                        edit(range, inserted, caret_in(breaks))
                    }
                    false => {
                        let ending = if at_end { "" } else { line_break };
                        let caret = if by_line { caret_in(0) } else { 0 };
                        edit(range, format!("{body}{ending}"), caret)
                    }
                };
            }
            let end = self
                .buffer
                .pos_to_char(end)
                .min(self.line_end(self.last_row()));
            let start = self.buffer.pos_to_char(start).min(end);
            let range = start..end;
            return match by_line {
                true => edit(range, format!("{line_break}{text}"), caret_in(breaks)),
                false => edit(range, text.clone(), caret_in(0)),
            };
        }

        let (row, col) = cursor.pos;
        let at = match (by_line, before) {
            (false, true) => self.buffer.pos_to_char((row, col)),
            (false, false) => self.buffer.pos_to_char((row, col + 1)),
            (true, true) => self.buffer.rope().line_to_char(row),
            (true, false) if row + 1 < self.buffer.len_lines() => {
                self.buffer.rope().line_to_char(row + 1)
            }
            (true, false) => {
                let body = text.strip_suffix(line_break).unwrap_or(&text);
                let end = self.buffer.len_chars();
                return edit(
                    end..end,
                    format!("{line_break}{body}"),
                    if after { breaks } else { caret_in(breaks) },
                );
            }
        };
        let caret = caret_in(0);
        edit(at..at, text, caret)
    }

    /// `r`：换掉光标起的几个字，或者选中的每个字。
    pub(super) fn replace_chars(&mut self, ch: char, count: usize, tab_size: u8) -> bool {
        let line_break = self.buffer.line_break();
        let with = |text: &str| -> String {
            let kept = |c: char| if matches!(c, '\n' | '\r') { c } else { ch };
            text.chars().map(kept).collect()
        };
        if self.has_any_selection() {
            let edits = self.cursor_ranges().map(|range| {
                let text = self.buffer.rope().slice(range.clone()).to_string();
                CursorEdit {
                    selected: 0..0,
                    ..CursorEdit::replace(range, with(&text))
                }
            });
            let edits = edits.collect();
            return self.commit_cursor_edits(edits, tab_size);
        }
        let cursors = self.cursors();
        let breaks = line_break.chars().count();
        let fits = |pos: &Pos| pos.1 + count <= self.buffer.line_grapheme_len(pos.0);
        if !cursors.iter().all(|cursor| fits(&cursor.pos)) {
            return false;
        }
        let ranges = cursors.iter().map(|cursor| {
            let (row, col) = cursor.pos;
            self.buffer.pos_to_char((row, col))..self.buffer.pos_to_char((row, col + count))
        });
        let ranges: Vec<Range<usize>> = ranges.collect();
        let rests = apart(ranges.clone());
        let edits = cursors
            .iter()
            .zip(ranges)
            .zip(rests)
            .map(|((cursor, range), rest)| {
                let (row, col) = cursor.pos;
                match ch {
                    '\n' => {
                        let indent = self.line_indent_before(self.indent_end(row).min(range.start));
                        let rest = self.buffer.rope().slice(range.end..self.line_end(row));
                        let blanks = rest
                            .chars()
                            .take_while(|ch| matches!(ch, ' ' | '\t'))
                            .count();
                        // 后面没有字了，就不留下一行空白。
                        let indent = if blanks == rest.len_chars() {
                            String::new()
                        } else {
                            indent
                        };
                        let caret = breaks + indent.chars().count().saturating_sub(1);
                        CursorEdit {
                            range: range.start..range.end + blanks,
                            inserted: format!("{line_break}{indent}"),
                            selected: caret..caret,
                        }
                    }
                    _ => {
                        // 前一个光标换过的字不再换一遍。
                        let count = col + count - self.buffer.char_to_pos(rest.start).1;
                        CursorEdit {
                            range: rest,
                            inserted: ch.to_string().repeat(count),
                            selected: count - 1..count - 1,
                        }
                    }
                }
            });
        let edits = edits.collect();
        self.commit_cursor_edits(edits, tab_size)
    }

    /// `~`：换大小写，光标往后走。
    pub(super) fn toggle_chars(&mut self, count: usize, tab_size: u8) -> bool {
        let ranges = self.cursors().into_iter().map(|cursor| {
            let (row, col) = cursor.pos;
            let end = (col + count).min(self.buffer.line_grapheme_len(row));
            self.buffer.pos_to_char((row, col))..self.buffer.pos_to_char((row, end))
        });
        let edits = apart(ranges.collect()).into_iter().map(|range| {
            let text = self.buffer.rope().slice(range.clone()).to_string();
            CursorEdit::replace(range, recase(&text, Operator::ToggleCase))
        });
        let edits = edits.collect();
        self.commit_cursor_edits(edits, tab_size)
    }

    /// `J`：把几行接成一行。
    pub(super) fn join_rows(&mut self, count: usize, spaced: bool, tab_size: u8) -> bool {
        let last_row = self.last_row();
        // 下面没有行可以接上来。
        let on_last_row = |cursor: &Cursor| match cursor.selected() {
            Some(_) => *covered(cursor).start() >= last_row,
            None => count <= 2 && cursor.pos.0 >= last_row,
        };
        let cursors = self.cursors();
        if cursors.iter().all(on_last_row) {
            let carets = cursors.iter().map(|cursor| Cursor::at(first_of(cursor)));
            let carets = carets.collect();
            self.set_cursors(carets);
            return false;
        }
        let areas = cursors.iter().map(|cursor| {
            let (first, last) = match cursor.selected() {
                Some(_) => {
                    let (first, last) = covered(cursor).into_inner();
                    (first, last.max(first + 1))
                }
                None => (cursor.pos.0, cursor.pos.0 + count.max(2) - 1),
            };
            Area {
                span: Span::Rows(first..=last.min(last_row).max(first)),
                caret: cursor.pos,
                goal_col: None,
            }
        });
        let areas = self.merge_overlapping(areas.collect());
        if areas.len() < cursors.len() {
            self.place_carets(&areas);
        }
        let edits = areas.iter().map(|area| {
            let (first, last) = self.rows_of(&area.span).into_inner();
            if first >= last {
                return CursorEdit::move_to(self.buffer.rope().line_to_char(first));
            }
            let mut text = self.buffer.line(first).into_owned();
            let mut caret = 0;
            for row in first + 1..=last {
                let line = self.buffer.line(row);
                if !spaced {
                    caret = text.chars().count();
                    text.push_str(&line);
                    continue;
                }
                let line = line.trim_start_matches([' ', '\t']);
                let ends_blank = text.ends_with([' ', '\t']) || text.is_empty();
                let glued = ends_blank || line.is_empty() || line.starts_with(')');
                caret = text.chars().count();
                if !glued {
                    text.push(' ');
                }
                text.push_str(line);
            }
            let start = self.buffer.rope().line_to_char(first);
            CursorEdit {
                range: start..self.line_end(last),
                inserted: text,
                selected: caret..caret,
            }
        });
        let edits = edits.collect();
        self.commit_cursor_edits(edits, tab_size)
    }

    /// 换成光标停在字上的选区：不管是用鼠标还是 Shift 选的，都能接着用 vim 的键。
    pub(in super::super) fn as_visual(&self, cursor: &Cursor) -> Cursor {
        let selection = cursor.selection.as_ref();
        if selection.is_some_and(|s| s.granularity().follows_caret()) {
            return cursor.clone();
        }
        let Some(selection) = cursor.selected() else {
            return self.visual(cursor.pos, cursor.pos, Granularity::Cell);
        };
        let (start, end) = selection.range();
        let last = self.buffer.char_to_pos(self.buffer.pos_to_char(end) - 1);
        match selection.cursor() == end {
            true => self.visual(start, last, Granularity::Cell),
            false => self.visual(last, start, Granularity::Cell),
        }
    }

    /// 从 `from` 上的字选到 `to` 上的字。
    pub(super) fn visual(&self, from: Pos, to: Pos, granularity: Granularity) -> Cursor {
        let mut selection = Selection::from_pos(from, granularity, self.buffer.rope());
        selection.extend_to(to, self.buffer.rope());
        Cursor {
            selection: Some(selection),
            ..Cursor::at(to)
        }
    }

    /// 可视模式里的 `iw` `a(`：选中那个对象，已经选了几个字时接着往外选。
    pub(super) fn select_object(&mut self, object: Object, around: bool, count: usize) -> bool {
        let selected = self.cursors().into_iter().map(|cursor| {
            let cursor = self.as_visual(&cursor);
            let selection = cursor.selection.as_ref()?;
            let (start, end) = selection.range();
            let range = self.buffer.pos_to_char(start)..self.buffer.pos_to_char(end);
            let origin = selection.origin();
            let forward = cursor.pos >= origin;
            let at = self.buffer.pos_to_char(cursor.pos);
            let extent = match object {
                Object::Word { big } if cursor.pos != origin => {
                    let at = self.extend_words(at, forward, big, around, count)?;
                    let caret = self.buffer.char_to_pos(at);
                    return Some(self.visual(origin, caret, Granularity::Cell));
                }
                Object::Paragraph if cursor.pos.0 != origin.0 => {
                    let row = self.extend_paragraphs(cursor.pos.0, forward, around, count)?;
                    return Some(self.visual(origin, (row, 0), selection.granularity()));
                }
                Object::Bracket(open) if cursor.pos != origin => {
                    let from = self.buffer.pos_to_char(cursor.pos.min(origin));
                    self.wider_bracket(from, &range, open, around, count)?
                }
                // 函数这样一层套一层的，选中的已经有这么大时再往外一层。
                Object::Function | Object::Class if cursor.pos != origin => {
                    let mut outwards = (count..count + 2)
                        .map_while(|count| self.object_at(at, object, around, count));
                    outwards.find(|extent| {
                        let (found, _) = self.extent_range(extent);
                        found.start < range.start || found.end + 1 > range.end
                    })?
                }
                _ => self.object_at(at, object, around, count)?,
            };
            let (found, by_rows) = self.extent_range(&extent);
            // 选中的正好是这一段，再按一次就接着往下选。
            let same = by_rows
                && selection.granularity() == Granularity::Row
                && found.start == range.start
                && {
                    let last = self.buffer.char_to_pos(found.end).0;
                    last == *covered(&cursor).end()
                };
            if same && object == Object::Paragraph {
                let row = self.extend_paragraphs(cursor.pos.0, forward, around, count)?;
                return Some(self.visual(origin, (row, 0), Granularity::Row));
            }
            if found.is_empty() && !by_rows {
                return None;
            }
            let from = self.buffer.char_to_pos(found.start);
            if by_rows {
                let last = self.buffer.char_to_pos(found.end).0;
                return Some(self.visual(from, (last, 0), Granularity::Row));
            }
            let last = self.buffer.char_to_pos(found.end - 1);
            Some(self.visual(from, last, Granularity::Cell))
        });
        let selected: Option<Vec<Cursor>> = selected.collect();
        let Some(selected) = selected else {
            return false;
        };
        self.set_cursors(selected);
        true
    }

    /// 对象占的范围，不含最后一行的换行符；第二个返回值说是不是整行。
    fn extent_range(&self, extent: &Extent) -> (Range<usize>, bool) {
        let span = match extent {
            Extent::Text(range) => Span::Text(range.clone()),
            Extent::Rows(rows) => Span::Rows(rows.clone()),
            Extent::Until(from, to, reach) => self.text_span(*from, *to, *reach, Operator::Yank).0,
        };
        let by_rows = matches!(span, Span::Rows(_));
        (self.span_range(&span), by_rows)
    }
}

/// 几段重叠时，后面的只留下前面没有的部分，每个字只动一次。顺序不变。
fn apart(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut order: Vec<usize> = (0..ranges.len()).collect();
    order.sort_by_key(|index| ranges[*index].start);
    let mut done = 0;
    for index in order {
        let range = &mut ranges[index];
        *range = range.start.max(done)..range.end.max(done);
        done = range.end;
    }
    ranges
}

/// 对选中的内容做完一件事之后，光标停在它的开头；整行选的，往上选时留在那一列。
fn first_of(cursor: &Cursor) -> Pos {
    let Some(selection) = cursor.selection.as_ref() else {
        return cursor.pos;
    };
    let origin = selection.origin();
    match selection.granularity() {
        Granularity::Row if cursor.pos.0 >= origin.0 => (selection.range().0 .0, 0),
        Granularity::Row => cursor.pos,
        _ => selection.range().0,
    }
}

/// `ys` 里写的那个字符代表哪一对。写左括号时里面各空一格。
fn surrounding(with: char) -> (String, String) {
    let (open, close) = match with {
        '(' => ("( ", " )"),
        ')' | 'b' => ("(", ")"),
        '{' => ("{ ", " }"),
        '}' | 'B' => ("{", "}"),
        '[' => ("[ ", " ]"),
        ']' | 'r' => ("[", "]"),
        '<' | '>' | 'a' => ("<", ">"),
        ch => return (ch.to_string(), ch.to_string()),
    };
    (open.to_string(), close.to_string())
}

fn recase(text: &str, operator: Operator) -> String {
    let toggled = |ch: char| -> String {
        match ch.is_uppercase() {
            true => ch.to_lowercase().collect(),
            false => ch.to_uppercase().collect(),
        }
    };
    match operator {
        Operator::Uppercase => text.to_uppercase(),
        Operator::Lowercase => text.to_lowercase(),
        _ => text.chars().map(toggled).collect(),
    }
}
