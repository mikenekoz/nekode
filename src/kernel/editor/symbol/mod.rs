//! 从语法树看一个符号是怎么声明的：源码里的写法、注释，以及写法里提到的类型。
//! 只认 Rust、Go、Python 和 C/C++。

mod python;

use super::outline::{function_declarator, outline_of, OutlineItem};
use super::syntax::{highlight_lines, is_comment_kind, HighlightSpan, SyntaxTrees};
use super::LanguageId;
use ropey::Rope;
use std::ops::Range;
use std::path::Path;
use tree_sitter::Node;

/// 再大的文件多半是生成的，解析它不值得让人等。
const MAX_BYTES: usize = 2 << 20;
/// 声明最多取这么多行。悬浮窗里能滚动，一般的结构体都能看全。
const MAX_SIGNATURE_LINES: usize = 100;
/// 一个声明里最多看这么多种类型。
const MAX_TYPE_NAMES: usize = 6;
const MAX_SUMMARY_CHARS: usize = 80;

/// 一行代码和它的高亮。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CodeLine {
    pub text: String,
    pub highlights: Vec<HighlightSpan>,
    /// 写着类型名的地方，从前到后。
    pub type_names: Vec<TypeName>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeName {
    /// 在这一行的哪几个字节。
    pub range: Range<usize>,
    /// 在源码里是第几个字符。
    pub at: usize,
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
    Function,
    /// 字段、宏、全局变量。
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub kind: SymbolKind,
    pub name: String,
    /// 源码里的写法，不含函数体。
    pub signature: Vec<CodeLine>,
    /// 去掉了注释符号的注释。
    pub comment: String,
    /// 写法里提到的各种类型在第几个字符，同一种只算一次。
    pub type_names: Vec<usize>,
    /// 类型的一句话写法，例如 `ValueDigest = [u8; 32]`。
    pub summary: CodeLine,
    pub detail: TypeDetail,
    /// 源码里没写它是什么类型，要看服务器推断的。只有 Python 会这样。
    pub is_untyped: bool,
}

impl Symbol {
    fn local(name: String) -> Self {
        Self {
            kind: SymbolKind::Local,
            name,
            signature: Vec::new(),
            comment: String::new(),
            type_names: Vec::new(),
            summary: CodeLine::default(),
            detail: TypeDetail::NameOnly,
            is_untyped: false,
        }
    }
}

/// 类型的一句话写法说清楚了多少。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeDetail {
    /// 只有名字，里面是什么这里看不到。
    #[default]
    NameOnly,
    /// 别名、元组结构体：一句话就说完了。
    Complete,
    /// 要看有哪些字段、哪几种取值。
    HasMembers,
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
        let line = self.code_lines(row..row + 1, &[]).pop().unwrap_or_default();
        let indent = line.text.len() - line.text.trim_start().len();
        line.slice(indent..line.text.len())
    }

    /// 大纲里这一项的名字写在第几个字符处；只起分组作用的没有。
    pub fn name_of(&self, item: &OutlineItem) -> Option<usize> {
        let mut waiting = vec![self.trees.main.root_node()];
        while let Some(node) = waiting.pop() {
            let (first, last) = (node.start_position().row, node.end_position().row);
            if first > item.line || last < item.line {
                continue;
            }
            let name = name_of(node).filter(|_| (first, last) == (item.line, item.end_line));
            if let Some(name) = name.filter(|name| self.text_of(*name) == item.name) {
                // C++ 的 `Foo::bar` 要的是最后那个词。
                let text = self.text(name.byte_range());
                let is_part = |ch: char| ch.is_alphanumeric() || ch == '_';
                let word = text.len() - text.trim_end_matches(is_part).len();
                return Some(self.rope.byte_to_char(name.end_byte() - word));
            }
            let mut cursor = node.walk();
            waiting.extend(node.named_children(&mut cursor));
        }
        None
    }

    /// 第 `char_offset` 个字符所在的那个词。
    pub fn word_around(&self, char_offset: usize) -> String {
        let is_part = |ch: &char| ch.is_alphanumeric() || *ch == '_';
        let at = char_offset.min(self.rope.len_chars());
        let before = self.rope.chars_at(at).reversed().take_while(is_part);
        let start = at - before.count();
        self.rope.chars_at(start).take_while(is_part).collect()
    }

    /// 第 `row` 行只是引入一个名字，或者给它写 `impl`，都不算用到。
    pub fn is_mention(&self, row: usize) -> bool {
        let line = self.rope.get_line(row);
        let blank = line.and_then(|line| line.chars().position(|ch| !ch.is_whitespace()));
        let Some(blank) = blank else {
            return false;
        };
        let byte = self.rope.char_to_byte(self.rope.line_to_char(row) + blank);
        let path = path_to(self.trees.main.root_node(), byte);
        path.iter().any(|node| match node.kind() {
            "use_declaration"
            | "import_declaration"
            | "import_statement"
            | "import_from_statement"
            | "preproc_include" => true,
            "impl_item" => node.start_position().row == row,
            _ => false,
        })
    }

    /// 名字写在第 `char_offset` 个字符处的那个符号。
    pub fn symbol_at(&self, char_offset: usize) -> Option<Symbol> {
        let byte = self.rope.try_char_to_byte(char_offset).ok()?;
        if self.language == LanguageId::Python {
            return self.python_symbol(byte);
        }
        let path = path_to(self.trees.main.root_node(), byte);
        let kind_of = |depth: usize| kind_of(self.language, path[depth], &path[..depth]);
        let (depth, kind) = (0..path.len())
            .rev()
            .find_map(|depth| Some((depth, kind_of(depth)?)))?;
        let node = path[depth];
        let name = self.word_at(byte);
        if kind == SymbolKind::Local {
            return Some(Symbol::local(name));
        }

        let whole = whole_declaration(node, &path[..depth]);
        let end = body_of(node).map_or(node.end_byte(), |body| body.start_byte());
        let types = self.types_in(whole, end);
        let (summary, detail) = match kind {
            SymbolKind::Type => {
                let (text, detail) = self.summary(node, &name);
                (self.with_type_names(text, &types), detail)
            }
            _ => Default::default(),
        };
        Some(Symbol {
            kind,
            signature: self.signature(whole.start_byte()..end, kind, &types),
            comment: self.comment(whole),
            type_names: match kind {
                SymbolKind::Type => Vec::new(),
                _ => self.different_types(&types, &name),
            },
            name,
            summary,
            detail,
            is_untyped: false,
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

    /// `types` 是可能写在这几行里的类型名。
    fn code_lines(&self, rows: Range<usize>, types: &[Range<usize>]) -> Vec<CodeLine> {
        let rows = rows.start..rows.end.min(self.rope.len_lines());
        let whole = |_| 0..usize::MAX;
        let highlights =
            highlight_lines(self.language, &self.trees, &self.rope, rows.clone(), whole);
        let lines = rows.zip(highlights).map(|(row, highlights)| {
            let text = self.rope.line(row).to_string();
            let start = self.rope.line_to_byte(row);
            let here = types.iter().filter(|name| {
                (start..start + text.len()).contains(&name.start) && name.end <= start + text.len()
            });
            let type_names = here.map(|name| TypeName {
                range: name.start - start..name.end - start,
                at: self.rope.byte_to_char(name.start),
            });
            let line = CodeLine {
                type_names: type_names.collect(),
                text,
                highlights,
            };
            line.slice(0..line.text.trim_end().len())
        });
        lines.collect()
    }

    fn signature(
        &self,
        bytes: Range<usize>,
        kind: SymbolKind,
        types: &[Range<usize>],
    ) -> Vec<CodeLine> {
        let text = self.text(bytes.clone());
        let is_python = self.language == LanguageId::Python;
        let is_extra = |ch: char| {
            ch.is_whitespace() || matches!(ch, ';' | ',' | '{') || (is_python && ch == ':')
        };
        let place = |byte: usize| {
            let row = self.rope.byte_to_line(byte);
            (row, byte - self.rope.line_to_byte(row))
        };
        let (first, from) = place(bytes.start);
        let (last, to) = place(bytes.start + text.trim_end_matches(is_extra).len());
        let blank = |line: &str| line.len() - line.trim_start().len();
        let indent = blank(&self.rope.line(first).to_string());
        let shown = |rows: Range<usize>| {
            let lines = rows.clone().zip(self.code_lines(rows, types));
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
                    return self.clean_comment(&self.text(node.byte_range()));
                }
                // 声明后面的逗号、分号。
                after = node.next_sibling().filter(|_| !node.is_named());
            }
        }
        comments.reverse();
        self.clean_comment(&comments.join("\n"))
    }

    /// 去掉注释符号，以及只用来分隔的 `-----`。
    fn clean_comment(&self, text: &str) -> String {
        let marks: &[&str] = match self.language {
            LanguageId::Python => &["#:", "#"],
            _ => &["///", "//!", "//", "/**", "/*", "*"],
        };
        let lines = text.lines().map(|line| {
            let line = line.trim();
            let line = line.strip_suffix("*/").unwrap_or(line);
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

    /// `node` 里直到 `end` 为止的所有类型名，从前到后。
    fn types_in(&self, node: Node<'_>, end: usize) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let mut waiting = vec![node];
        while let Some(node) = waiting.pop() {
            if node.start_byte() >= end {
                continue;
            }
            if node.kind() == "type_identifier" {
                found.push(node.byte_range());
                continue;
            }
            let mut cursor = node.walk();
            let children: Vec<_> = node.named_children(&mut cursor).collect();
            waiting.extend(children.into_iter().rev());
        }
        found
    }

    /// 各种类型第一次出现在第几个字符，不算自己。
    fn different_types(&self, types: &[Range<usize>], own: &str) -> Vec<usize> {
        let mut seen = vec![own.to_string(), "Self".to_string()];
        let mut found = Vec::new();
        for name in types {
            let text = self.text(name.clone());
            // Go 的方法属于哪个类型，看着调用的地方就知道。
            let is_receiver = self.is_go_receiver(name.start);
            if !is_receiver && !seen.contains(&text) && found.len() < MAX_TYPE_NAMES {
                seen.push(text);
                found.push(self.rope.byte_to_char(name.start));
            }
        }
        found
    }

    fn is_go_receiver(&self, byte: usize) -> bool {
        if self.language != LanguageId::Go {
            return false;
        }
        let path = path_to(self.trees.main.root_node(), byte);
        path.windows(2).any(|pair| {
            pair[0].kind() == "method_declaration"
                && pair[0].child_by_field_name("receiver") == Some(pair[1])
        })
    }

    /// 一句话的写法是重新拼的，在里面找出各个类型名。
    fn with_type_names(&self, text: String, types: &[Range<usize>]) -> CodeLine {
        let mut line = CodeLine {
            text,
            ..Default::default()
        };
        let mut from = 0;
        for name in types {
            let word = self.text(name.clone());
            let Some(start) = find_word(&line.text[from..], &word) else {
                continue;
            };
            let range = from + start..from + start + word.len();
            from = range.end;
            line.type_names.push(TypeName {
                range,
                at: self.rope.byte_to_char(name.start),
            });
        }
        line
    }

    /// 类型的一句话写法。
    fn summary(&self, node: Node<'_>, name: &str) -> (String, TypeDetail) {
        use TypeDetail::{Complete, HasMembers, NameOnly};
        let field = |name: &str| node.child_by_field_name(name);
        let is = |what: &str, has_members: bool| {
            let detail = if has_members { HasMembers } else { NameOnly };
            (format!("{name} {what}"), detail)
        };
        let has_body = field("body").is_some();
        let alias = |target: String| (shortened(format!("{name} = {target}")), Complete);
        match node.kind() {
            "struct_item" => match field("body") {
                Some(body) if body.kind() == "ordered_field_declaration_list" => {
                    let fields = self.text_of(body).replace("pub ", "");
                    (shortened(format!("{name}{fields}")), Complete)
                }
                _ => is("struct", has_body),
            },
            "enum_item" | "enum_specifier" => is("enum", has_body),
            "union_item" | "union_specifier" => is("union", has_body),
            "trait_item" => is("trait", has_body),
            "struct_specifier" => is("struct", has_body),
            "class_specifier" => is("class", has_body),
            "type_item" | "type_alias" | "alias_declaration" => match field("type") {
                Some(target) => alias(self.text_of(target)),
                None => is("type", false),
            },
            "type_spec" => match field("type") {
                Some(target) if target.kind() == "struct_type" => is("struct", true),
                Some(target) if target.kind() == "interface_type" => is("interface", true),
                Some(target) => {
                    let text = format!("{name} {}", self.text_of(target));
                    (shortened(text), Complete)
                }
                None => is("type", false),
            },
            "type_definition" => match (field("type"), field("declarator")) {
                (Some(target), _) if is_c_record(target) => is(
                    target.kind().trim_end_matches("_specifier"),
                    target.child_by_field_name("body").is_some(),
                ),
                (Some(target), Some(own)) if own.kind() == "type_identifier" => {
                    alias(self.text_of(target))
                }
                // 函数指针、数组：名字在中间，只能照抄。
                _ => {
                    let text = self.text_of(node);
                    let text = text.trim_start_matches("typedef ").trim_end_matches(';');
                    (shortened(text.to_string()), Complete)
                }
            },
            _ => is("type", false),
        }
    }
}

impl CodeLine {
    /// 去掉原来的缩进，换成 `indent`。
    fn indented(&self, indent: &str) -> Self {
        let mut line = Self {
            text: indent.to_string(),
            ..Default::default()
        };
        line.append(&self.trimmed());
        line
    }

    fn trimmed(&self) -> Self {
        let blank = self.text.len() - self.text.trim_start().len();
        self.slice(blank..self.text.trim_end().len().max(blank))
    }

    fn append(&mut self, next: &Self) {
        let start = self.text.len();
        self.text.push_str(&next.text);
        self.highlights
            .extend(next.highlights.iter().map(|span| HighlightSpan {
                start: start + span.start,
                end: start + span.end,
                kind: span.kind,
            }));
        self.type_names
            .extend(next.type_names.iter().map(|name| TypeName {
                range: start + name.range.start..start + name.range.end,
                at: name.at,
            }));
    }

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
        let type_names = self.type_names.iter();
        let type_names = type_names
            .filter(|name| part.start <= name.range.start && name.range.end <= part.end)
            .map(|name| TypeName {
                range: name.range.start - part.start..name.range.end - part.start,
                at: name.at,
            });
        Self {
            text: self.text[part.clone()].to_string(),
            highlights: highlights.collect(),
            type_names: type_names.collect(),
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
        let type_names = self.type_names.iter().map(|name| TypeName {
            range: moved[name.range.start]..moved[name.range.end],
            at: name.at,
        });
        Self {
            highlights: highlights.filter(|span| span.start < span.end).collect(),
            type_names: type_names.collect(),
            text,
        }
    }
}

fn is_known(language: LanguageId) -> bool {
    matches!(
        language,
        LanguageId::Rust
            | LanguageId::Go
            | LanguageId::Python
            | LanguageId::C
            | LanguageId::Cpp
            | LanguageId::Cuda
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
    use SymbolKind::{Abstract, Constant, Function, Local, Other, Type};
    let is_inside = |kind: &str| ancestors.iter().any(|node| node.kind() == kind);
    Some(match language {
        LanguageId::Rust => match node.kind() {
            "function_item" => Function,
            "field_declaration" | "enum_variant" | "macro_definition" => Other,
            "function_signature_item" => Abstract,
            "const_item" | "static_item" => Constant,
            "struct_item" | "enum_item" | "union_item" | "trait_item" | "type_item" => Type,
            "let_declaration" | "parameter" | "self_parameter" | "closure_parameters"
            | "match_pattern" | "for_expression" | "let_condition" | "type_parameters"
            | "block" | "mod_item" | "impl_item" => Local,
            _ => return None,
        },
        LanguageId::Go => match node.kind() {
            "function_declaration" | "method_declaration" => Function,
            "field_declaration" => Other,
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
            "function_definition" => Function,
            "declaration" if is_inside("compound_statement") => Local,
            "declaration" | "field_declaration" if function_declarator(node).is_some() => Function,
            "declaration" | "field_declaration" | "preproc_def" | "preproc_function_def" => Other,
            "enumerator" => Constant,
            "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier"
            | "type_definition" | "alias_declaration" => Type,
            "parameter_declaration"
            | "optional_parameter_declaration"
            | "compound_statement"
            | "for_range_loop"
            | "namespace_definition"
            | "template_parameter_list" => Local,
            _ => return None,
        },
    })
}

/// 函数、类型的名字。
fn name_of(node: Node<'_>) -> Option<Node<'_>> {
    let name = node.child_by_field_name("name");
    name.or_else(|| function_declarator(node)?.child_by_field_name("declarator"))
        .or_else(|| {
            let is_typedef = node.kind() == "type_definition";
            is_typedef.then(|| node.child_by_field_name("declarator"))?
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

/// C 的 struct、union、enum，以及 C++ 的 class。
fn is_c_record(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier"
    )
}

/// `word` 作为一个完整的词第一次出现在哪里。
pub fn find_word(text: &str, word: &str) -> Option<usize> {
    let is_part = |ch: char| ch.is_alphanumeric() || ch == '_';
    let mut places = text.match_indices(word);
    let place = places.find(|(at, _)| {
        !text[..*at].ends_with(is_part) && !text[at + word.len()..].starts_with(is_part)
    });
    place.map(|(at, _)| at)
}

fn shortened(text: String) -> String {
    match text.char_indices().nth(MAX_SUMMARY_CHARS) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/editor/symbol.rs"]
mod tests;
