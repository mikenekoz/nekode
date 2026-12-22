//! 文本对象：`iw` `a(` `if` 这些一眼看得出头尾的一段。

use super::super::state::EditorTabState;
use super::motion::Reach;
use super::walk::Walker;
use crate::core::edit::Object;
use std::ops::{Range, RangeInclusive};
use tree_sitter::Node;

/// 对象占的地方。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Extent {
    /// 字符偏移。
    Text(Range<usize>),
    Rows(RangeInclusive<usize>),
    /// 到第二个位置为止；落在行首时按操作符的规矩收回上一行。
    Until(usize, usize, Reach),
}

/// 往外数括号时最多看多远，免得没配对的括号拖慢很大的文件。
const MAX_BRACKET_SCAN: usize = 2_000_000;

impl EditorTabState {
    /// `at` 处的对象，`count` 个连在一起（括号则是往外数几层）。
    pub(super) fn object_at(
        &self,
        at: usize,
        object: Object,
        around: bool,
        count: usize,
    ) -> Option<Extent> {
        match object {
            Object::Word { big } => self.word_object(at, big, around, count),
            Object::Paragraph => self.paragraph_object(at, around, count).map(Extent::Rows),
            Object::Quote(quote) => {
                let range = self.quote_object(at, quote, around, count)?;
                Some(Extent::Text(range))
            }
            Object::Bracket(open) => self.bracket_object(at, open, around, count),
            Object::Function => self.declaration(at, is_function, around, count),
            Object::Class => self.declaration(at, is_class, around, count),
            Object::Argument => self.argument(at, around, count).map(Extent::Text),
        }
    }

    fn word_object(&self, at: usize, big: bool, around: bool, count: usize) -> Option<Extent> {
        let mut walker = Walker::new(self.buffer.rope(), at, big);
        walker.start_of_run();
        let mut start = walker.at;
        let mut blank_after = false;
        let mut reach = Reach::Through;

        // 光标下的词（或空白），`around` 时连同后面的空白（或词）。
        if walker.is_blank() == around {
            if !walker.word_end(1, true, true) {
                return None;
            }
        } else {
            walker.next_word(1, true);
            match walker.is_line_start() {
                // 文件末尾的空行，走不动。
                _ if walker.at == start => None,
                true => walker.back_char(),
                false => walker.back(),
            };
            blank_after = around;
        }
        if count > 1 {
            reach = self.more_words(&mut walker, around, count - 1)?;
        }
        // 后面没有空白可带，就带上前面的；行首的缩进不动。
        let ends_in_text = !walker.is_blank() || (walker.is_line_start() && !blank_after);
        if around && blank_after && ends_in_text {
            let mut before = Walker::new(self.buffer.rope(), start, big);
            if !before.is_line_start() {
                before.back();
                before.start_of_run();
                if before.is_blank() && !before.is_line_start() {
                    start = before.at;
                }
            }
        }
        Some(Extent::Until(start, walker.at, reach))
    }

    /// 从 `walker` 停着的字往后再走 `count` 个词（或空白），停在最后一个字上。
    fn more_words(&self, walker: &mut Walker, around: bool, count: usize) -> Option<Reach> {
        let mut reach = Reach::Through;
        for left in (0..count).rev() {
            reach = Reach::Through;
            walker.next_char()?;
            if around == walker.is_blank() {
                if !walker.word_end(1, true, true) {
                    return None;
                }
                continue;
            }
            if !walker.next_word(1, true) && left > 0 {
                return None;
            }
            match walker.is_line_start() {
                true => reach = Reach::Before,
                false => {
                    walker.back();
                }
            }
        }
        Some(reach)
    }

    /// 已经选了几个字，光标在 `at`：再往 `forward` 那边多选 `count` 个词，返回光标的新位置。
    pub(super) fn extend_words(
        &self,
        at: usize,
        forward: bool,
        big: bool,
        around: bool,
        count: usize,
    ) -> Option<usize> {
        let mut walker = Walker::new(self.buffer.rope(), at, big);
        if forward {
            self.more_words(&mut walker, around, count)?;
            return Some(walker.at);
        }
        for _ in 0..count {
            walker.back_char()?;
            let moved = match around == walker.is_blank() {
                true => walker.previous_word(1, true),
                false => {
                    let moved = walker.previous_word_end(1, true);
                    walker.next_char();
                    moved
                }
            };
            if !moved {
                return None;
            }
        }
        Some(walker.at)
    }

    /// 已经选了几行，光标在 `row`：再往 `forward` 那边多选 `count` 段，返回光标的新位置。
    pub(super) fn extend_paragraphs(
        &self,
        start: usize,
        forward: bool,
        around: bool,
        count: usize,
    ) -> Option<usize> {
        let mut row = start;
        let last = self.last_row();
        let is_blank = |row: usize| self.buffer.line(row).trim().is_empty();
        let next = |row: usize| match forward {
            true => (row < last).then_some(row + 1),
            false => row.checked_sub(1),
        };
        for _ in 0..count {
            let mut before = None;
            for _ in 0..1 + usize::from(around) {
                let Some(first) = next(row) else {
                    match before.is_none() && row == start {
                        true => return None,
                        false => return Some(row),
                    }
                };
                let blank = is_blank(first);
                if before == Some(blank) {
                    break;
                }
                before = Some(blank);
                row = first;
                while let Some(more) = next(row).filter(|row| is_blank(*row) == blank) {
                    row = more;
                }
            }
        }
        Some(row)
    }

    fn paragraph_object(
        &self,
        at: usize,
        around: bool,
        count: usize,
    ) -> Option<RangeInclusive<usize>> {
        let last = self.last_row();
        let is_blank = |row: usize| self.buffer.line(row).trim().is_empty();
        let mut start = self.buffer.rope().char_to_line(at).min(last);
        let blank_in_front = is_blank(start);
        while start > 0 && is_blank(start - 1) == blank_in_front {
            start -= 1;
        }
        // 数到哪一行之前为止。
        let mut end = start;
        while end <= last && is_blank(end) {
            end += 1;
        }
        let mut left = count - usize::from(!around && blank_in_front);
        while left > 0 {
            left -= 1;
            if end > last {
                return None;
            }
            let blank_next = !around && is_blank(end);
            if around || !blank_next {
                end += 1;
                while end <= last && !is_blank(end) {
                    end += 1;
                }
            }
            if left == 0 && blank_in_front && around {
                break;
            }
            while (around || blank_next) && end <= last && is_blank(end) {
                end += 1;
            }
        }
        if around && !blank_in_front && !is_blank(end - 1) {
            while start > 0 && is_blank(start - 1) {
                start -= 1;
            }
        }
        Some(start..=end - 1)
    }

    fn quote_object(
        &self,
        at: usize,
        quote: char,
        around: bool,
        count: usize,
    ) -> Option<Range<usize>> {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(at);
        let line_start = rope.line_to_char(row);
        let line: Vec<char> = self.buffer.line(row).chars().collect();
        let col = at - line_start;
        let mut quotes = Vec::new();
        let mut index = 0;
        while index < line.len() {
            match line[index] {
                '\\' => index += 1,
                ch if ch == quote => quotes.push(index),
                _ => {}
            }
            index += 1;
        }
        let (open, close) = match quotes.binary_search(&col) {
            // 光标就在引号上：从行首起两两配对，看它是哪一半。
            Ok(index) => {
                let open = index - index % 2;
                (quotes[open], *quotes.get(open + 1)?)
            }
            // 前面有引号就从它算起，否则用后面第一对。
            Err(index) => {
                let open = index.saturating_sub(1);
                (*quotes.get(open)?, *quotes.get(open + 1)?)
            }
        };
        let blanks = |mut index: usize| {
            while matches!(line.get(index), Some(' ' | '\t')) {
                index += 1;
            }
            index
        };
        let range = match (around, count) {
            (false, 0 | 1) => open + 1..close,
            (false, _) => open..close + 1,
            (true, _) => match blanks(close + 1) {
                end if end > close + 1 => open..end,
                end => {
                    let before = line[..open].iter().rev();
                    let blank = before.take_while(|ch| matches!(ch, ' ' | '\t')).count();
                    open - blank..end
                }
            },
        };
        Some(line_start + range.start..line_start + range.end)
    }

    fn bracket_object(&self, at: usize, open: char, around: bool, count: usize) -> Option<Extent> {
        let found = match self.enclosing(at, open, 1) {
            None if count > 1 => None,
            None => self.next_pair(at, open),
            Some(_) => self.enclosing(at, open, count),
        };
        found.map(|pair| self.between(pair, around))
    }

    /// 已经从 `from` 起选了 `selected`：外面第 `count` 层括号，总要比选中的大。
    pub(super) fn wider_bracket(
        &self,
        from: usize,
        selected: &Range<usize>,
        open: char,
        around: bool,
        count: usize,
    ) -> Option<Extent> {
        let outside = from
            .checked_sub(1)
            .and_then(|at| self.enclosing(at, open, 1));
        if outside.is_none() {
            return self
                .next_pair(from, open)
                .map(|pair| self.between(pair, around));
        }
        let mut at = from;
        for _ in 0..count {
            at = self.enclosing(at.checked_sub(1)?, open, 1)?.0;
        }
        let found = self.between(self.enclosing(at, open, 1)?, around);
        let same = matches!(&found, Extent::Text(range) if range == selected)
            || matches!(found, Extent::Until(start, end, _) if (start..end) == *selected);
        if !same {
            return Some(found);
        }
        let pair = self.enclosing(at.checked_sub(1)?, open, 1)?;
        Some(self.between(pair, around))
    }

    /// 一对括号，`around` 时含括号自己。
    fn between(&self, (open, close): (usize, usize), around: bool) -> Extent {
        if around {
            return Extent::Until(open, close, Reach::Through);
        }
        let rope = self.buffer.rope();
        let mut inside = Walker::new(rope, open, false);
        inside.next_char();
        let start = inside.at;
        let line_start = rope.line_to_char(rope.char_to_line(close));
        let leads = rope.slice(line_start..close).chars();
        let is_brace = rope.char(open) == '{';
        let on_own_line = match is_brace {
            true => leads.into_iter().all(|ch| matches!(ch, ' ' | '\t')),
            false => line_start == close,
        };
        // 右括号自己一行：它前面的缩进不算里面的内容。
        let end = if on_own_line { line_start } else { close };
        if end <= start {
            let at = start.min(close);
            return Extent::Text(at..at);
        }
        Extent::Until(start, end, Reach::Before)
    }

    /// 光标不在括号里时，用后面的第一对。
    fn next_pair(&self, at: usize, open: char) -> Option<(usize, usize)> {
        let mut after = self.buffer.rope().chars_at(at).take(MAX_BRACKET_SCAN);
        let start = at + after.position(|ch| ch == open)?;
        self.enclosing(start, open, 1)
    }

    /// 包着 `at` 的第 `count` 层括号，两半各在哪里。
    pub(super) fn enclosing(&self, at: usize, open: char, count: usize) -> Option<(usize, usize)> {
        let close = match open {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '<' => '>',
            _ => return None,
        };
        let rope = self.buffer.rope();
        // 光标自己在字符串里时，字符串里的括号才算数。
        let in_text = at < rope.len_chars() && self.is_in_string_or_comment_at_char(at);
        let mut literals = self.literals();
        let mut skips = |at: usize| !in_text && literals.contains(rope.char_to_byte(at));

        // 缩进里按 `i{` 时，从这一行的第一个字算起。
        let mut from = at;
        while open == '{' && matches!(rope.get_char(from), Some(' ' | '\t')) {
            let line_start = rope.line_to_char(rope.char_to_line(from));
            let mut before = rope.slice(line_start..from).chars();
            if !before.all(|ch| matches!(ch, ' ' | '\t')) {
                break;
            }
            from += 1;
        }
        let mut start = None;
        let mut left = count.max(1);
        let mut depth = 0usize;
        if rope.get_char(from) == Some(open) && !skips(from) {
            left -= 1;
            start = Some(from);
        }
        let before = rope.chars_at(from).reversed().take(MAX_BRACKET_SCAN);
        for (back, ch) in before.enumerate() {
            if left == 0 {
                break;
            }
            let at = from - 1 - back;
            if (ch != open && ch != close) || skips(at) {
                continue;
            }
            if ch == close {
                depth += 1;
            } else if depth > 0 {
                depth -= 1;
            } else {
                left -= 1;
                start = Some(at);
            }
        }
        let start = start.filter(|_| left == 0)?;

        let mut depth = 0usize;
        let after = rope.chars_at(start + 1).take(MAX_BRACKET_SCAN);
        for (step, ch) in after.enumerate() {
            let at = start + 1 + step;
            if (ch != open && ch != close) || skips(at) {
                continue;
            }
            if ch == open {
                depth += 1;
            } else if depth > 0 {
                depth -= 1;
            } else {
                return Some((start, at));
            }
        }
        None
    }

    /// 包着 `at` 的第 `count` 层函数或类型。里面是大括号之间的几行，或者冒号下面那一段。
    fn declaration(
        &self,
        at: usize,
        wanted: fn(&str) -> bool,
        around: bool,
        count: usize,
    ) -> Option<Extent> {
        let rope = self.buffer.rope();
        let row = rope.char_to_line(at);
        // 光标停在缩进里时，从这一行的第一个字找起。
        let at = at.max(rope.line_to_char(row) + self.indent_col(row));
        let byte = rope.char_to_byte(at.min(rope.len_chars()));
        let root = self.syntax()?.tree().root_node();
        let node = root.descendant_for_byte_range(byte, byte)?;
        let ancestors = std::iter::successors(Some(node), Node::parent);
        let mut found = ancestors.filter(|node| wanted(node.kind()) && body_of(*node).is_some());
        let node = found.nth(count - 1)?;
        let body = body_of(node)?;
        if around {
            // Python 的装饰器、C++ 的 `template<…>` 也是它的一部分。
            let wraps = |parent: &Node| {
                matches!(
                    parent.kind(),
                    "decorated_definition" | "template_declaration" | "export_statement"
                )
            };
            let node = node.parent().filter(wraps).unwrap_or(node);
            return Some(Extent::Rows(node.start_position().row..=last_row_of(node)));
        }
        if rope.get_char(rope.byte_to_char(body.start_byte())) != Some('{') {
            let first = body.start_position().row;
            return match first == node.start_position().row {
                true => Some(Extent::Text(self.char_range(body))),
                false => Some(Extent::Rows(first..=last_row_of(body))),
            };
        }
        let (first, last) = (body.start_position().row + 1, last_row_of(body));
        if first < last {
            return Some(Extent::Rows(first..=last - 1));
        }
        let range = self.char_range(body);
        Some(Extent::Text(
            range.start + 1..range.end.saturating_sub(1).max(range.start + 1),
        ))
    }

    fn char_range(&self, node: Node) -> Range<usize> {
        let rope = self.buffer.rope();
        rope.byte_to_char(node.start_byte())..rope.byte_to_char(node.end_byte())
    }

    /// 括号里逗号隔开的一项；`around` 时连同一边的逗号。
    fn argument(&self, at: usize, around: bool, count: usize) -> Option<Range<usize>> {
        let pairs = ['(', '[', '{'].into_iter();
        let (open, close) = pairs
            .filter_map(|open| self.enclosing(at, open, 1))
            .max_by_key(|(open, _)| *open)?;
        let rope = self.buffer.rope();
        let mut literals = self.literals();
        let mut depth = 0usize;
        let mut commas = Vec::new();
        for (step, ch) in rope.slice(open + 1..close).chars().enumerate() {
            if !matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | ',') {
                continue;
            }
            let at = open + 1 + step;
            if literals.contains(rope.char_to_byte(at)) {
                continue;
            }
            match ch {
                ',' if depth == 0 => commas.push(at),
                ',' => {}
                '(' | '[' | '{' => depth += 1,
                _ => depth = depth.saturating_sub(1),
            }
        }
        let first = commas.partition_point(|comma| *comma < at);
        let last = (first + count - 1).min(commas.len());
        let from = first.checked_sub(1).map_or(open, |index| commas[index]) + 1;
        let to = commas.get(last).copied().unwrap_or(close);
        let is_blank = |ch: &char| ch.is_whitespace();
        let item = rope.slice(from..to);
        let lead = item.chars().take_while(is_blank).count();
        let trail = item.chars_at(item.len_chars()).reversed();
        let trail = trail.take_while(is_blank).count();
        let inner = from + lead..(to - trail).max(from + lead);
        if inner.is_empty() || !around {
            return (!inner.is_empty()).then_some(inner);
        }
        if let Some(comma) = commas.get(last) {
            let after = rope.slice(comma + 1..close);
            let blanks = after.chars().take_while(|ch| matches!(ch, ' ' | '\t'));
            return Some(inner.start..comma + 1 + blanks.count());
        }
        // 最后一项后面没有逗号，去掉它前面的。
        let start = first
            .checked_sub(1)
            .map_or(inner.start, |index| commas[index]);
        Some(start..inner.end)
    }
}

fn is_function(kind: &str) -> bool {
    let names = ["function", "method", "closure", "lambda", "constructor"];
    names.iter().any(|name| kind.contains(name))
}

fn is_class(kind: &str) -> bool {
    let names = [
        "class",
        "struct",
        "enum",
        "impl",
        "trait",
        "interface",
        "union",
        "namespace",
    ];
    names.iter().any(|name| kind.contains(name))
}

fn body_of(node: Node<'_>) -> Option<Node<'_>> {
    node.child_by_field_name("body")
}

/// 有些语法把换行符也算进节点，这时它的末尾在下一行开头。
fn last_row_of(node: Node<'_>) -> usize {
    let end = node.end_position();
    match end.column == 0 && end.row > node.start_position().row {
        true => end.row - 1,
        false => end.row,
    }
}
