//! 从语法树看一个符号是怎么声明的：源码里的写法、注释，以及写法里提到的类型。
//! 只认 Rust、Go 和 C/C++。

use super::outline::{outline_of, OutlineItem};
use super::syntax::{highlight_lines, is_comment_kind, HighlightSpan, SyntaxTrees};
use super::LanguageId;
use ropey::Rope;
use std::ops::Range;
use std::path::Path;
use tree_sitter::Node;

/// 再大的文件多半是生成的，解析它不值得让人等。
const MAX_BYTES: usize = 2 << 20;
/// 声明最多显示这么多行，长的结构体只看开头。
const MAX_SIGNATURE_LINES: usize = 10;
/// 一个声明里最多看这么多种类型。
const MAX_TYPE_NAMES: usize = 6;
const MAX_SUMMARY_CHARS: usize = 80;

/// 一行代码和它的高亮。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CodeLine {
    pub text: String,
    pub highlights: Vec<HighlightSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    /// 局部变量、参数、模块：源码里的写法说明不了什么，看服务器的说明。
    Local,
    /// 服务器会算出它的值。
    Constant,
    Type,
    /// 只有声明的方法，做什么要看谁实现了它。
    Abstract,
    /// 字段、函数、宏、全局变量。
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub kind: SymbolKind,
    /// 源码里的写法，不含函数体。
    pub signature: Vec<CodeLine>,
    /// 去掉了注释符号的注释。
    pub comment: String,
    /// 写法里提到的类型在第几个字符。
    pub type_names: Vec<usize>,
    /// 类型的一句话写法，例如 `ValueDigest = [u8; 32]`。
    pub summary: String,
    /// 类型的别名：没有注释，写法本身也说明了它是什么。
    pub is_alias: bool,
}

/// 一份源码和它的语法树。
pub struct SourceFile {
    language: LanguageId,
    rope: Rope,
    trees: SyntaxTrees,
}

impl SourceFile {
    /// 不认识的语言，或者太大时没有。
    pub fn parse(path: &Path, rope: Rope) -> Option<Self> {
        let language = LanguageId::from_path(path).filter(|language| is_known(*language))?;
        if rope.len_bytes() > MAX_BYTES {
            return None;
        }
        let trees = SyntaxTrees::parse(language, &rope, None, None)?;
        Some(Self {
            language,
            rope,
            trees,
        })
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn outline(&self) -> Vec<OutlineItem> {
        outline_of(self.language, &self.trees.main, &self.rope)
    }

    /// 第 `row` 行，去掉缩进。
    pub fn line(&self, row: usize) -> CodeLine {
        let line = self.code_lines(row..row + 1).pop().unwrap_or_default();
        let indent = line.text.len() - line.text.trim_start().len();
        line.slice(indent..line.text.len())
    }

    /// 名字写在第 `char_offset` 个字符处的那个符号。
    pub fn symbol_at(&self, char_offset: usize) -> Option<Symbol> {
        let byte = self.rope.try_char_to_byte(char_offset).ok()?;
        let path = path_to(self.trees.main.root_node(), byte);
        let kind_of = |depth: usize| kind_of(self.language, path[depth], &path[..depth]);
        let (depth, kind) = (0..path.len())
            .rev()
            .find_map(|depth| Some((depth, kind_of(depth)?)))?;
        let node = path[depth];
        if kind == SymbolKind::Local {
            return Some(Symbol {
                kind,
                signature: Vec::new(),
                comment: String::new(),
                type_names: Vec::new(),
                summary: String::new(),
                is_alias: false,
            });
        }

        let whole = whole_declaration(node, &path[..depth]);
        let end = body_of(node).map_or(node.end_byte(), |body| body.start_byte());
        let name = self.word_at(byte);
        let (summary, is_alias) = match kind {
            SymbolKind::Type => self.summary(node, &name),
            _ => Default::default(),
        };
        Some(Symbol {
            kind,
            signature: self.signature(whole.start_byte()..end, kind),
            comment: self.comment(whole),
            type_names: match kind {
                SymbolKind::Type => Vec::new(),
                _ => self.type_names(node, end, &name),
            },
            summary,
            is_alias,
        })
    }

    fn text(&self, bytes: Range<usize>) -> String {
        let slice = self.rope.get_byte_slice(bytes);
        slice.map(|text| text.to_string()).unwrap_or_default()
    }

    /// 压成一行的原文。
    fn text_of(&self, node: Node<'_>) -> String {
        let text = self.text(node.byte_range());
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn word_at(&self, byte: usize) -> String {
        let rest = self.rope.byte_slice(byte..).chars();
        rest.take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect()
    }

    fn code_lines(&self, rows: Range<usize>) -> Vec<CodeLine> {
        let rows = rows.start..rows.end.min(self.rope.len_lines());
        let whole = |_| 0..usize::MAX;
        let highlights =
            highlight_lines(self.language, &self.trees, &self.rope, rows.clone(), whole);
        let lines = rows.zip(highlights).map(|(row, highlights)| {
            let text = self.rope.line(row).to_string();
            let line = CodeLine { text, highlights };
            line.slice(0..line.text.trim_end().len())
        });
        lines.collect()
    }

    fn signature(&self, bytes: Range<usize>, kind: SymbolKind) -> Vec<CodeLine> {
        let text = self.text(bytes.clone());
        let is_extra = |ch: char| ch.is_whitespace() || matches!(ch, ';' | ',' | '{');
        let place = |byte: usize| {
            let row = self.rope.byte_to_line(byte);
            (row, byte - self.rope.line_to_byte(row))
        };
        let (first, from) = place(bytes.start);
        let (last, to) = place(bytes.start + text.trim_end_matches(is_extra).len());
        let blank = |line: &str| line.len() - line.trim_start().len();
        let indent = blank(&self.rope.line(first).to_string());
        let shown = |rows: Range<usize>| {
            let lines = rows.clone().zip(self.code_lines(rows));
            lines.map(|(row, line)| {
                let start = if row == first {
                    from
                } else {
                    blank(&line.text).min(indent)
                };
                let end = if row == last { to } else { line.text.len() };
                line.slice(start..end)
            })
        };

        if last - first < MAX_SIGNATURE_LINES {
            let mut lines: Vec<_> = shown(first..last + 1).collect();
            if let [line] = &mut lines[..] {
                *line = line.squeezed();
            }
            return lines;
        }
        let mut lines: Vec<_> = shown(first..first + MAX_SIGNATURE_LINES - 2).collect();
        lines.push(CodeLine {
            text: "    …".to_string(),
            ..Default::default()
        });
        // 类型的最后一行是右括号。
        if kind == SymbolKind::Type {
            lines.extend(shown(last..last + 1));
        }
        lines
    }

    /// 声明上面紧挨着的注释；没有的话，看同一行后面的。
    fn comment(&self, node: Node<'_>) -> String {
        let mut comments = Vec::new();
        let mut top = node.start_position().row;
        let mut before = node.prev_sibling();
        while let Some(node) = before {
            let is_comment = is_comment_kind(node.kind());
            // Rust 的文档注释把行尾的换行也算进来。
            let end = node.end_position();
            let last_row = end.row - usize::from(end.column == 0 && end.row > 0);
            if !(is_comment || node.kind() == "attribute_item") || last_row + 1 < top {
                break;
            }
            before = node.prev_sibling();
            // 上一个声明后面的注释，说的不是这一个。
            let row = node.start_position().row;
            if before.is_some_and(|before| before.end_position().row == row && !ends_line(before)) {
                break;
            }
            top = row;
            if is_comment {
                let text = self.text(node.byte_range());
                comments.push(text.trim_end().to_string());
            }
        }
        if comments.is_empty() {
            let row = node.end_position().row;
            let mut after = node.next_sibling();
            while let Some(node) = after.filter(|node| node.start_position().row == row) {
                if is_comment_kind(node.kind()) {
                    return clean_comment(&self.text(node.byte_range()));
                }
                // 声明后面的逗号、分号。
                after = node.next_sibling().filter(|_| !node.is_named());
            }
        }
        comments.reverse();
        clean_comment(&comments.join("\n"))
    }

    fn type_names(&self, node: Node<'_>, end: usize, own: &str) -> Vec<usize> {
        let mut seen = vec![own.to_string(), "Self".to_string()];
        let mut found = Vec::new();
        let mut waiting = vec![node];
        while let Some(node) = waiting.pop() {
            if node.start_byte() >= end || found.len() == MAX_TYPE_NAMES {
                continue;
            }
            if node.kind() == "type_identifier" {
                let name = self.text(node.byte_range());
                if !seen.contains(&name) {
                    seen.push(name);
                    found.push(self.rope.byte_to_char(node.start_byte()));
                }
                continue;
            }
            // Go 的方法属于哪个类型，看着调用的地方就知道。
            let receiver = node.child_by_field_name("receiver");
            let is_method = node.kind() == "method_declaration";
            let mut cursor = node.walk();
            let children: Vec<_> = node
                .named_children(&mut cursor)
                .filter(|child| !is_method || Some(*child) != receiver)
                .collect();
            waiting.extend(children.into_iter().rev());
        }
        found
    }

    /// 类型的一句话写法，以及它是不是别名。
    fn summary(&self, node: Node<'_>, name: &str) -> (String, bool) {
        let field = |name: &str| node.child_by_field_name(name);
        let is = |what: &str| (format!("{name} {what}"), false);
        let alias = |target: String| (shortened(format!("{name} = {target}")), true);
        match node.kind() {
            "struct_item" => match field("body") {
                Some(body) if body.kind() == "ordered_field_declaration_list" => {
                    let fields = self.text_of(body).replace("pub ", "");
                    (shortened(format!("{name}{fields}")), false)
                }
                _ => is("struct"),
            },
            "enum_item" | "enum_specifier" => is("enum"),
            "union_item" | "union_specifier" => is("union"),
            "trait_item" => is("trait"),
            "struct_specifier" => is("struct"),
            "class_specifier" => is("class"),
            "type_item" | "type_alias" | "alias_declaration" => match field("type") {
                Some(target) => alias(self.text_of(target)),
                None => is("type"),
            },
            "type_spec" => match field("type") {
                Some(target) if target.kind() == "struct_type" => is("struct"),
                Some(target) if target.kind() == "interface_type" => is("interface"),
                Some(target) => (shortened(format!("{name} {}", self.text_of(target))), true),
                None => is("type"),
            },
            "type_definition" => match (field("type"), field("declarator")) {
                (Some(target), _)
                    if target.kind().ends_with("_specifier")
                        && target.kind() != "sized_type_specifier" =>
                {
                    is(target.kind().trim_end_matches("_specifier"))
                }
                (Some(target), Some(own)) if own.kind() == "type_identifier" => {
                    alias(self.text_of(target))
                }
                // 函数指针、数组：名字在中间，只能照抄。
                _ => {
                    let text = self.text_of(node);
                    let text = text.trim_start_matches("typedef ").trim_end_matches(';');
                    (shortened(text.to_string()), true)
                }
            },
            _ => is("type"),
        }
    }
}

impl CodeLine {
    pub fn slice(&self, part: Range<usize>) -> Self {
        let highlights = self.highlights.iter().filter_map(|span| {
            let start = span.start.max(part.start);
            let end = span.end.min(part.end);
            (start < end).then(|| HighlightSpan {
                start: start - part.start,
                end: end - part.start,
                kind: span.kind,
            })
        });
        Self {
            text: self.text[part.clone()].to_string(),
            highlights: highlights.collect(),
        }
    }

    /// 为了和上下行对齐而加的空格只留一个。
    fn squeezed(&self) -> Self {
        if self.text.contains(['"', '\'', '`']) {
            return self.clone();
        }
        let mut text = String::new();
        // 原来的每个字节现在在哪里。
        let mut moved = Vec::with_capacity(self.text.len() + 1);
        for ch in self.text.chars() {
            moved.extend(std::iter::repeat_n(text.len(), ch.len_utf8()));
            match ch.is_whitespace() {
                true if text.ends_with(' ') => {}
                true => text.push(' '),
                false => text.push(ch),
            }
        }
        moved.push(text.len());
        let highlights = self.highlights.iter().map(|span| HighlightSpan {
            start: moved[span.start.min(self.text.len())],
            end: moved[span.end.min(self.text.len())],
            kind: span.kind,
        });
        let highlights = highlights.filter(|span| span.start < span.end).collect();
        Self { text, highlights }
    }
}

fn is_known(language: LanguageId) -> bool {
    matches!(
        language,
        LanguageId::Rust | LanguageId::Go | LanguageId::C | LanguageId::Cpp | LanguageId::Cuda
    )
}

/// 从根到最靠里、盖住 `byte` 的节点。
fn path_to(root: Node<'_>, byte: usize) -> Vec<Node<'_>> {
    let mut path = vec![root];
    let mut cursor = root.walk();
    while cursor.goto_first_child_for_byte(byte).is_some() {
        if cursor.node().start_byte() > byte {
            break;
        }
        path.push(cursor.node());
    }
    path
}

/// `node` 声明的是什么；它不是声明时没有。
fn kind_of(language: LanguageId, node: Node<'_>, ancestors: &[Node<'_>]) -> Option<SymbolKind> {
    use SymbolKind::{Abstract, Constant, Local, Other, Type};
    let is_inside = |kind: &str| ancestors.iter().any(|node| node.kind() == kind);
    Some(match language {
        LanguageId::Rust => match node.kind() {
            "function_item" | "field_declaration" | "enum_variant" | "macro_definition" => Other,
            "function_signature_item" => Abstract,
            "const_item" | "static_item" => Constant,
            "struct_item" | "enum_item" | "union_item" | "trait_item" | "type_item" => Type,
            "let_declaration" | "parameter" | "self_parameter" | "closure_parameters"
            | "match_pattern" | "for_expression" | "let_condition" | "type_parameters"
            | "block" | "mod_item" | "impl_item" => Local,
            _ => return None,
        },
        LanguageId::Go => match node.kind() {
            "function_declaration" | "method_declaration" | "field_declaration" => Other,
            "method_elem" | "method_spec" => Abstract,
            "const_spec" => Constant,
            "type_spec" | "type_alias" => Type,
            "var_spec" if !is_inside("block") => Other,
            "var_spec"
            | "parameter_declaration"
            | "variadic_parameter_declaration"
            | "type_parameter_declaration"
            | "short_var_declaration"
            | "range_clause"
            | "block" => Local,
            _ => return None,
        },
        _ => match node.kind() {
            "function_definition"
            | "field_declaration"
            | "preproc_def"
            | "preproc_function_def" => Other,
            "declaration" if !is_inside("compound_statement") => Other,
            "enumerator" => Constant,
            "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier"
            | "type_definition" | "alias_declaration" => Type,
            "declaration"
            | "parameter_declaration"
            | "optional_parameter_declaration"
            | "compound_statement"
            | "for_range_loop"
            | "namespace_definition"
            | "template_parameter_list" => Local,
            _ => return None,
        },
    })
}

/// 不属于写法的那一段：函数体，宏的各条规则。
fn body_of(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "function_item" | "function_definition" | "function_declaration" | "method_declaration" => {
            node.child_by_field_name("body")
        }
        "macro_definition" => node.child_by_field_name("name")?.next_sibling(),
        _ => None,
    }
}

/// 注释和关键字写在外面一层的，算上那一层。
fn whole_declaration<'t>(node: Node<'t>, ancestors: &[Node<'t>]) -> Node<'t> {
    let Some(parent) = ancestors.last() else {
        return node;
    };
    let wraps = match parent.kind() {
        // Go 的 `type (…)` 里有好几个时，各有各的注释。
        "type_declaration" | "const_declaration" | "var_declaration" => {
            parent.named_child_count() == 1
                && parent.start_position().row == node.start_position().row
        }
        "template_declaration" | "type_definition" => true,
        _ => false,
    };
    match wraps {
        true => *parent,
        false => node,
    }
}

/// 节点后面已经换行了：Rust 的文档注释包括行尾的换行。
fn ends_line(node: Node<'_>) -> bool {
    node.end_position().column == 0
}

fn shortened(text: String) -> String {
    match text.char_indices().nth(MAX_SUMMARY_CHARS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

/// 去掉注释符号，以及只用来分隔的 `-----`。
fn clean_comment(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let line = line.trim();
        let line = line.strip_suffix("*/").unwrap_or(line);
        let marks = ["///", "//!", "//", "/**", "/*", "*"];
        let line = marks
            .iter()
            .find_map(|mark| line.strip_prefix(mark))
            .unwrap_or(line);
        let line = line.strip_prefix(' ').unwrap_or(line).trim_end();
        match line.chars().any(char::is_alphanumeric) || line.starts_with("```") {
            true => line,
            false => "",
        }
    });
    let lines: Vec<&str> = lines.collect();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/symbol.rs"]
mod tests;
