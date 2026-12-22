//! 从语法树得出每一行各段文字的类别。

use crate::core::perf;
use crate::kernel::language::LanguageId;
use ropey::{Rope, RopeSlice};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ops::Range;
use tree_sitter::{Node, Tree};

use super::parse::SyntaxTrees;
use super::util::{is_comment_kind, is_regex_kind, is_string_kind};
use super::{c, data, go, js, markup, python, rust, sql, HighlightKind, HighlightSpan};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AbsHighlightSpan {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) kind: HighlightKind,
    pub(super) depth: usize,
}

/// 超过这么多字节的行，每次只算看得见的那一段。
const LONG_LINE: usize = 4096;

/// 第 `lines` 行各自的高亮，超出文件末尾的部分忽略。很长的行只算 `part(行号)` 给出的那一段
/// （行内的字节范围）。只看涉及的节点，和文件多大、一行多长都无关。
pub fn highlight_lines(
    language: LanguageId,
    trees: &SyntaxTrees,
    rope: &Rope,
    lines: Range<usize>,
    part: impl Fn(usize) -> Range<usize>,
) -> Vec<Vec<HighlightSpan>> {
    let _scope = perf::scope("syntax.highlight");
    let is_long = |line: usize| rope.line(line).len_bytes() > LONG_LINE;
    let lines: Vec<usize> = (lines.start..lines.end.min(rope.len_lines())).collect();
    let mut highlights = Vec::with_capacity(lines.len());
    // 连着的普通行一起算，长行单独算。
    for run in lines.chunk_by(|line, next| !is_long(*line) && !is_long(*next)) {
        let lines = run[0]..run[0] + run.len();
        let start = rope.line_to_byte(lines.start);
        let end = rope.line_to_byte(lines.end);
        let bytes = match is_long(lines.start) {
            true => {
                let part = part(lines.start);
                let at = |byte: usize| rope.char_to_byte(rope.byte_to_char(end.min(start + byte)));
                at(part.start)..at(part.end.min(end))
            }
            false => start..end,
        };
        let spans = collect_highlights(language, trees, rope, bytes);
        highlights.extend(spans_by_line(rope, lines, &spans));
    }
    highlights
}

/// 单独一段代码，例如 Markdown 里的代码块。
pub struct CodeSnippet {
    language: LanguageId,
    text: Rope,
    trees: Option<SyntaxTrees>,
}

impl CodeSnippet {
    pub fn new(language: LanguageId, text: Rope) -> Self {
        let trees = SyntaxTrees::parse(language, &text, None);
        Self {
            language,
            text,
            trees,
        }
    }

    pub fn is(&self, language: LanguageId, text: RopeSlice<'_>) -> bool {
        self.language == language && self.text.len_bytes() == text.len_bytes() && self.text == text
    }

    /// 第 `lines` 行各自的高亮。
    pub fn highlight(&self, lines: Range<usize>) -> Vec<Vec<HighlightSpan>> {
        let whole = |_| 0..usize::MAX;
        match &self.trees {
            Some(trees) => highlight_lines(self.language, trees, &self.text, lines, whole),
            None => vec![Vec::new(); lines.len()],
        }
    }
}

fn collect_highlights(
    language: LanguageId,
    trees: &SyntaxTrees,
    rope: &Rope,
    bytes: Range<usize>,
) -> Vec<AbsHighlightSpan> {
    let mut spans = classify_nodes(language, &trees.main, rope, bytes.clone());
    // 嵌入的代码压在外层语言上面。
    for (language, tree) in &trees.embedded {
        let embedded = classify_nodes(*language, tree, rope, bytes.clone());
        spans.extend(embedded.into_iter().map(|mut span| {
            span.depth += EMBEDDED_DEPTH;
            span
        }));
    }
    let spans = normalize_overlapping_highlight_spans(spans, bytes.start, bytes.end);

    // 这两种语法不认识的关键字和宏，再按文字补上。
    let fallback = match language {
        LanguageId::C | LanguageId::Cpp => c::collect_fallback_spans,
        LanguageId::Sql => sql::collect_fallback_spans,
        _ => return spans,
    };
    let missing = fallback(rope, bytes.start, bytes.end, &spans);
    if missing.is_empty() {
        return spans;
    }
    let spans = spans.into_iter().chain(missing).collect();
    normalize_overlapping_highlight_spans(spans, bytes.start, bytes.end)
}

/// 比任何真实的嵌套都深。
const EMBEDDED_DEPTH: usize = 1 << 20;

fn classify_nodes(
    language: LanguageId,
    tree: &Tree,
    rope: &Rope,
    bytes: Range<usize>,
) -> Vec<AbsHighlightSpan> {
    let mut spans = Vec::new();
    visit_nodes(tree, bytes, |node, depth| {
        let Some(kind) = classify_node(language, node, rope) else {
            return true;
        };
        spans.push(AbsHighlightSpan {
            start: node.start_byte(),
            end: node.end_byte(),
            kind,
            depth,
        });
        !kind.is_leaf()
    });
    spans
}

/// 先根遍历与 `bytes` 有重叠的节点，`visit` 返回要不要进它的子节点。
/// 用游标直接跳到范围内的第一个子节点，不逐个看前面的，大文件里也只花可见范围的时间。
pub(super) fn visit_nodes<'a>(
    tree: &'a Tree,
    bytes: Range<usize>,
    mut visit: impl FnMut(Node<'a>, usize) -> bool,
) {
    let mut cursor = tree.walk();
    let mut depth = 0;
    loop {
        let node = cursor.node();
        let is_past_end = node.start_byte() >= bytes.end;
        let is_inside = !is_past_end && node.end_byte() > bytes.start;
        if is_inside
            && visit(node, depth)
            && cursor.goto_first_child_for_byte(bytes.start).is_some()
        {
            depth += 1;
            continue;
        }
        let mut has_next = !is_past_end && cursor.goto_next_sibling();
        while !has_next {
            if !cursor.goto_parent() {
                return;
            }
            depth -= 1;
            has_next = cursor.goto_next_sibling();
        }
    }
}

/// 把 `spans`（都在 `lines` 这些行里）按行分开，偏移改成从行首算起。
fn spans_by_line(
    rope: &Rope,
    lines: Range<usize>,
    spans: &[AbsHighlightSpan],
) -> Vec<Vec<HighlightSpan>> {
    let mut by_line: Vec<Vec<HighlightSpan>> = vec![Vec::new(); lines.len()];
    for span in spans {
        for line in rope.byte_to_line(span.start)..=rope.byte_to_line(span.end - 1) {
            let line_start = rope.line_to_byte(line);
            let line_end = rope.line_to_byte(line + 1);
            let start = span.start.max(line_start) - line_start;
            let end = span.end.min(line_end) - line_start;
            let spans = &mut by_line[line - lines.start];
            match spans.last_mut() {
                Some(last) if last.kind == span.kind && start <= last.end => last.end = end,
                _ => spans.push(HighlightSpan {
                    start,
                    end,
                    kind: span.kind,
                }),
            }
        }
    }
    by_line
}

pub(super) fn normalize_overlapping_highlight_spans(
    spans: Vec<AbsHighlightSpan>,
    start_byte: usize,
    end_byte: usize,
) -> Vec<AbsHighlightSpan> {
    if spans.is_empty() || start_byte >= end_byte {
        return Vec::new();
    }

    let mut active_keys = Vec::with_capacity(spans.len());
    let mut events = Vec::with_capacity(spans.len().saturating_mul(2));
    for (seq, span) in spans.into_iter().enumerate() {
        let clipped_start = span.start.max(start_byte);
        let clipped_end = span.end.min(end_byte);
        if clipped_start >= clipped_end {
            continue;
        }

        let id = active_keys.len();
        active_keys.push(ActiveSpanKey::from_span(span, seq));
        events.push(SpanEvent {
            pos: clipped_start,
            kind: SpanEventKind::Start,
            id,
        });
        events.push(SpanEvent {
            pos: clipped_end,
            kind: SpanEventKind::End,
            id,
        });
    }

    if events.is_empty() {
        return Vec::new();
    }

    events.sort_by(|a, b| {
        a.pos
            .cmp(&b.pos)
            .then_with(|| match (a.kind, b.kind) {
                (SpanEventKind::End, SpanEventKind::Start) => Ordering::Less,
                (SpanEventKind::Start, SpanEventKind::End) => Ordering::Greater,
                _ => Ordering::Equal,
            })
            .then(a.id.cmp(&b.id))
    });

    let mut active: BTreeSet<ActiveSpanKey> = BTreeSet::new();
    let mut flattened: Vec<AbsHighlightSpan> = Vec::with_capacity(events.len() / 2);
    let mut prev_pos = events[0].pos;

    for event in events {
        if prev_pos < event.pos {
            if let Some(top) = active.iter().next_back() {
                flattened.push(AbsHighlightSpan {
                    start: prev_pos,
                    end: event.pos,
                    kind: top.kind,
                    depth: top.depth,
                });
            }
            prev_pos = event.pos;
        }

        let key = active_keys[event.id];
        match event.kind {
            SpanEventKind::Start => {
                active.insert(key);
            }
            SpanEventKind::End => {
                active.remove(&key);
            }
        }
    }

    merge_adjacent_abs_spans(&mut flattened);
    flattened
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpanEventKind {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpanEvent {
    pos: usize,
    kind: SpanEventKind,
    id: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveSpanKey {
    depth: usize,
    len: usize,
    start: usize,
    end: usize,
    seq: usize,
    kind: HighlightKind,
}

impl ActiveSpanKey {
    fn from_span(span: AbsHighlightSpan, seq: usize) -> Self {
        Self {
            depth: span.depth,
            len: span.end.saturating_sub(span.start),
            start: span.start,
            end: span.end,
            seq,
            kind: span.kind,
        }
    }
}

impl Ord for ActiveSpanKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.depth
            .cmp(&other.depth)
            .then_with(|| other.len.cmp(&self.len))
            .then_with(|| other.start.cmp(&self.start))
            .then_with(|| other.end.cmp(&self.end))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

impl PartialOrd for ActiveSpanKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn merge_adjacent_abs_spans(spans: &mut Vec<AbsHighlightSpan>) {
    if spans.len() <= 1 {
        return;
    }

    let mut out: Vec<AbsHighlightSpan> = Vec::with_capacity(spans.len());
    for span in spans.drain(..) {
        if let Some(prev) = out.last_mut() {
            if prev.kind == span.kind && prev.depth == span.depth && span.start <= prev.end {
                prev.end = prev.end.max(span.end);
                continue;
            }
        }
        out.push(span);
    }
    *spans = out;
}

fn classify_node(language: LanguageId, node: Node<'_>, rope: &Rope) -> Option<HighlightKind> {
    let kind = node.kind();

    if is_comment_kind(kind) {
        return Some(HighlightKind::Comment);
    }
    if is_regex_kind(kind) {
        return Some(HighlightKind::Regex);
    }
    if language == LanguageId::Python && is_string_kind(kind) {
        if let Some(kind) = python::classify(node, rope, language) {
            return Some(kind);
        }
    }
    if is_string_kind(kind) {
        return Some(HighlightKind::String);
    }
    if kind.contains("integer") || kind.contains("float") || kind.contains("number") {
        return Some(HighlightKind::Number);
    }
    if kind.ends_with("_literal") && (kind.contains("int") || kind.contains("imaginary")) {
        return Some(HighlightKind::Number);
    }
    if matches!(kind, "primitive_type" | "predefined_type") {
        return Some(HighlightKind::TypeBuiltin);
    }
    if kind == "type_identifier" {
        return Some(HighlightKind::Type);
    }
    if matches!(
        kind,
        "attribute_item" | "inner_attribute_item" | "decorator"
    ) {
        return Some(HighlightKind::Attribute);
    }
    if kind == "lifetime" {
        return Some(HighlightKind::Lifetime);
    }
    if matches!(language, LanguageId::C | LanguageId::Cpp) {
        if let Some(kind) = c::classify_preprocessor(kind) {
            return Some(kind);
        }
    }
    match language {
        LanguageId::Rust => {
            if let Some(kind) = rust::classify(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::Go => {
            if let Some(kind) = go::classify(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::Python => {
            if let Some(kind) = python::classify(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::C | LanguageId::Cpp => {
            if let Some(kind) = c::classify(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::Java => {}
        LanguageId::Sql => {
            if let Some(kind) = sql::classify(kind) {
                return Some(kind);
            }
        }
        LanguageId::JavaScript | LanguageId::TypeScript | LanguageId::Jsx | LanguageId::Tsx => {
            if let Some(kind) = js::classify(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::Json | LanguageId::Yaml | LanguageId::Toml | LanguageId::Markdown => {}
        LanguageId::Html | LanguageId::Xml => {
            if let Some(kind) = markup::classify_markup(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::Css => {
            if let Some(kind) = markup::classify_css(node, rope, language) {
                return Some(kind);
            }
        }
        LanguageId::Bash => {
            if let Some(kind) = markup::classify_bash(node, rope, language) {
                return Some(kind);
            }
        }
    }
    if is_keyword(language, kind) {
        return Some(HighlightKind::Keyword);
    }
    None
}

fn is_keyword(language: LanguageId, kind: &str) -> bool {
    match language {
        LanguageId::Rust => rust::is_keyword(kind),
        LanguageId::Go => go::is_keyword(kind),
        LanguageId::Python => python::is_keyword(kind),
        LanguageId::C => c::is_c_keyword(kind),
        LanguageId::Cpp => c::is_cpp_keyword(kind),
        LanguageId::Java => c::is_java_keyword(kind),
        LanguageId::JavaScript | LanguageId::TypeScript | LanguageId::Jsx | LanguageId::Tsx => {
            js::is_keyword(kind)
        }
        LanguageId::Json => data::is_json_keyword(kind),
        LanguageId::Yaml => data::is_yaml_keyword(kind),
        LanguageId::Toml => data::is_toml_keyword(kind),
        LanguageId::Sql => sql::is_keyword(kind),
        LanguageId::Html | LanguageId::Xml => false,
        LanguageId::Css => false,
        LanguageId::Bash => markup::is_bash_keyword(kind),
        LanguageId::Markdown => false,
    }
}
