//! Python 的符号。类型写在标注里，说明写在定义下面的字符串里，类有哪些属性要到 `__init__` 里找。

use super::{path_to, CodeLine, SourceFile, Symbol, SymbolKind, TypeDetail, MAX_SIGNATURE_LINES};
use std::ops::Range;
use tree_sitter::Node;

const INDENT: &str = "    ";
/// 等号右边可能是一大张表，只看开头。
const MAX_VALUE_LINES: usize = 5;

/// 到处都是、不用解释的类型。
const PLAIN_TYPES: [&str; 28] = [
    "Annotated",
    "Any",
    "Callable",
    "ClassVar",
    "Final",
    "Iterable",
    "Iterator",
    "Literal",
    "Mapping",
    "None",
    "Optional",
    "Self",
    "Sequence",
    "Union",
    "bool",
    "bytes",
    "complex",
    "dict",
    "float",
    "frozenset",
    "int",
    "list",
    "object",
    "set",
    "str",
    "tuple",
    "type",
    "TypeAlias",
];

impl SourceFile {
    pub(super) fn python_symbol(&self, byte: usize) -> Option<Symbol> {
        let path = path_to(self.trees.main.root_node(), byte);
        let kind_at = |depth: usize| self.python_kind(path[depth], &path[..depth], byte);
        let (depth, kind) = (0..path.len())
            .rev()
            .find_map(|depth| Some((depth, kind_at(depth)?)))?;
        let node = path[depth];
        let name = match name_of(node) {
            Some(name) => self.text(name.byte_range()),
            None => self.word_around(self.rope.byte_to_char(byte)),
        };
        if kind == SymbolKind::Local {
            return Some(Symbol::local(name));
        }

        // 装饰器写在外面一层。
        let outer = path[..depth].last();
        let is_outer = |node: &&Node<'_>| {
            matches!(node.kind(), "decorated_definition" | "expression_statement")
        };
        let whole = outer.filter(is_outer).copied().unwrap_or(node);
        let body = node.child_by_field_name("body");
        let mut types = self.annotations(whole);
        if kind == SymbolKind::Type && body.is_some() {
            types.extend(own_name(node));
            types.sort_by_key(|name| name.start);
        }
        let end = body.map_or(whole.end_byte(), |body| body.start_byte());
        let mut signature = self.signature(whole.start_byte()..end, kind, &types);
        let mut summary = CodeLine::default();
        let mut detail = TypeDetail::NameOnly;
        match (kind, body) {
            (SymbolKind::Type, Some(body)) => {
                let members = self.class_members(body, &types);
                if let Some(header) = signature.last_mut() {
                    header.text.push(':');
                }
                if !members.is_empty() {
                    detail = TypeDetail::HasMembers;
                }
                signature.extend(members);
                if signature.len() > MAX_SIGNATURE_LINES {
                    signature.truncate(MAX_SIGNATURE_LINES - 1);
                    signature.push(ellipsis());
                }
                let what = if self.is_enum(node) { "enum" } else { "class" };
                summary = self.with_type_names(format!("{name} {what}"), &own_name(node));
            }
            (SymbolKind::Type, None) => {
                if let Some(target) = node.child_by_field_name("right") {
                    // 原来分几行写的，并成一行后去掉括号里多出来的空格和逗号。
                    let target = self.text_of(target);
                    let target = target.replace("[ ", "[").replace("( ", "(");
                    let target = target.replace(", ]", "]").replace(", )", ")");
                    let text = format!("{name} = {target}");
                    let names = [own_name(node), self.annotations(whole)].concat();
                    summary = self.with_type_names(super::shortened(text), &names);
                    detail = TypeDetail::Complete;
                }
            }
            (SymbolKind::Other, _) if signature.len() > MAX_VALUE_LINES => {
                signature.truncate(MAX_VALUE_LINES - 1);
                signature.push(ellipsis());
            }
            _ => {}
        }
        let docs = body.map_or(whole.next_named_sibling(), |body| body.named_child(0));
        let docs = docs.and_then(|node| self.docstring(node));
        Some(Symbol {
            kind,
            comment: docs.unwrap_or_else(|| self.comment(whole)),
            type_names: match kind {
                SymbolKind::Type => Vec::new(),
                _ => {
                    let here = types.iter().filter(|name| name.start < end).cloned();
                    self.different_types(&here.collect::<Vec<_>>(), &name)
                }
            },
            is_untyped: kind == SymbolKind::Other && node.child_by_field_name("type").is_none(),
            name,
            signature,
            summary,
            detail,
        })
    }

    /// `node` 声明的是什么；它不是声明时没有。
    fn python_kind(
        &self,
        node: Node<'_>,
        ancestors: &[Node<'_>],
        byte: usize,
    ) -> Option<SymbolKind> {
        Some(match node.kind() {
            "class_definition" | "type_alias_statement" => SymbolKind::Type,
            "function_definition" => match self.is_abstract(node) {
                true => SymbolKind::Abstract,
                false => SymbolKind::Function,
            },
            "assignment" => {
                let target = node.child_by_field_name("left")?;
                if !target.byte_range().contains(&byte) {
                    return None;
                }
                let scope = ancestors.iter().rev().map(|node| node.kind());
                let mut scope = scope
                    .filter(|kind| matches!(*kind, "function_definition" | "class_definition"));
                match target.kind() {
                    // `self.x = …`
                    "attribute" => SymbolKind::Other,
                    "identifier" if scope.next() == Some("function_definition") => {
                        SymbolKind::Local
                    }
                    "identifier" if self.is_type_alias(node) => SymbolKind::Type,
                    "identifier" => SymbolKind::Other,
                    _ => SymbolKind::Local,
                }
            }
            "parameters"
            | "lambda_parameters"
            | "for_statement"
            | "for_in_clause"
            | "as_pattern"
            | "named_expression"
            | "with_statement"
            | "except_clause"
            | "case_clause"
            | "import_statement"
            | "import_from_statement"
            | "block" => SymbolKind::Local,
            _ => return None,
        })
    }

    /// `Digest: TypeAlias = bytes`，或者没写标注的 `Backend = Literal["a", "b"]`。
    fn is_type_alias(&self, assignment: Node<'_>) -> bool {
        if let Some(annotation) = assignment.child_by_field_name("type") {
            return self.text_of(annotation).ends_with("TypeAlias");
        }
        let field = |name: &str| assignment.child_by_field_name(name);
        let (Some(name), Some(target)) = (field("left"), field("right")) else {
            return false;
        };
        // 照惯例，大写开头又不是全大写的是类型。
        let name = self.text(name.byte_range());
        let is_type_name =
            name.starts_with(char::is_uppercase) && name.contains(char::is_lowercase);
        let is_type = match target.kind() {
            "subscript" | "binary_operator" | "attribute" | "identifier" => true,
            "call" => self.text_of(target).starts_with("NewType("),
            _ => false,
        };
        is_type_name && is_type
    }

    fn is_enum(&self, class: Node<'_>) -> bool {
        let bases = class.child_by_field_name("superclasses");
        bases.is_some_and(|bases| self.text_of(bases).contains("Enum"))
    }

    /// 函数体里什么都没做：接口、抽象方法。
    fn is_abstract(&self, function: Node<'_>) -> bool {
        let Some(body) = function.child_by_field_name("body") else {
            return false;
        };
        let mut cursor = body.walk();
        let is_empty = body
            .named_children(&mut cursor)
            .all(|node| match node.kind() {
                "pass_statement" | "comment" => true,
                "raise_statement" => self.text_of(node).contains("NotImplementedError"),
                "expression_statement" => node
                    .named_child(0)
                    .is_some_and(|node| matches!(node.kind(), "ellipsis" | "string")),
                _ => false,
            });
        is_empty
    }

    /// 标注、基类、别名右边提到的类型，从前到后。`torch.Tensor` 要的是最后那个词。
    fn annotations(&self, node: Node<'_>) -> Vec<Range<usize>> {
        let mut found = Vec::new();
        let mut waiting = vec![(node, false)];
        while let Some((node, is_type)) = waiting.pop() {
            let name = match node.kind() {
                "string" | "comment" | "keyword_argument" => continue,
                "identifier" if is_type => Some(node),
                "attribute" if is_type => node.child_by_field_name("attribute"),
                _ => None,
            };
            if let Some(name) = name {
                if !PLAIN_TYPES.contains(&self.text(name.byte_range()).as_str()) {
                    found.push(name.byte_range());
                }
                continue;
            }
            let bases = node.child_by_field_name("superclasses");
            let target = match node.kind() {
                "assignment" if self.is_type_alias(node) => node.child_by_field_name("right"),
                _ => None,
            };
            let mut cursor = node.walk();
            let children: Vec<_> = node.named_children(&mut cursor).collect();
            waiting.extend(children.into_iter().rev().map(|child| {
                let starts = child.kind() == "type" || [bases, target].contains(&Some(child));
                (child, is_type || starts)
            }));
        }
        found
    }

    /// 类里有什么：写在类里的字段，`__init__` 里设的属性，然后是各个方法。
    fn class_members(&self, body: Node<'_>, types: &[Range<usize>]) -> Vec<CodeLine> {
        let row_of = |node: Node<'_>| self.first_row(node, types).indented(INDENT);
        let mut fields = Vec::new();
        let mut attributes = Vec::new();
        let mut methods = Vec::new();
        // 紧挨在上面的注释，说的是下面这个字段。
        let mut comments: Vec<Node<'_>> = Vec::new();
        let mut after_field = false;
        let mut cursor = body.walk();
        for statement in body.named_children(&mut cursor) {
            let was_field = std::mem::take(&mut after_field);
            let above = std::mem::take(&mut comments);
            let definition = statement.child_by_field_name("definition");
            let inner = definition.unwrap_or(statement);
            match inner.kind() {
                "comment" => {
                    comments = above;
                    let row = inner.start_position().row;
                    let is_alone =
                        self.rope.line(row).chars().find(|ch| !ch.is_whitespace()) == Some('#');
                    if is_alone {
                        comments.push(inner);
                    }
                }
                "expression_statement" => {
                    let kind = inner.named_child(0).map(|node| node.kind());
                    if kind == Some("assignment") {
                        fields.extend(above.into_iter().map(row_of));
                        fields.push(row_of(inner));
                        after_field = true;
                    } else if kind == Some("string") && was_field {
                        fields.push(row_of(inner));
                    }
                }
                "function_definition" => {
                    let name = inner.child_by_field_name("name");
                    let name = name.map_or(String::new(), |name| self.text(name.byte_range()));
                    if name == "__init__" {
                        attributes = self.attributes_set_in(inner, types);
                    } else if name.starts_with("__") {
                        continue;
                    }
                    let mut decorators = statement.walk();
                    let decorators = statement.named_children(&mut decorators);
                    let decorators = decorators.filter(|node| {
                        let how = ["@property", "@classmethod", "@staticmethod"];
                        how.contains(&self.text_of(*node).as_str())
                    });
                    methods.extend(decorators.map(row_of));
                    methods.push(self.header(inner, types).indented(INDENT));
                }
                "class_definition" => methods.push(self.header(inner, types).indented(INDENT)),
                _ => {}
            }
        }
        [fields, attributes, methods].concat()
    }

    /// 方法里第一次给 `self` 的各个属性赋值的地方。
    fn attributes_set_in(&self, method: Node<'_>, types: &[Range<usize>]) -> Vec<CodeLine> {
        let mut seen = Vec::new();
        let mut lines = Vec::new();
        let mut waiting: Vec<_> = method.child_by_field_name("body").into_iter().collect();
        while let Some(node) = waiting.pop() {
            if matches!(
                node.kind(),
                "function_definition" | "class_definition" | "lambda"
            ) {
                continue;
            }
            if node.kind() == "assignment" {
                let target = node.child_by_field_name("left");
                let target = target.filter(|target| target.kind() == "attribute");
                let owner = target.and_then(|target| target.child_by_field_name("object"));
                let is_own = owner.is_some_and(|owner| self.text(owner.byte_range()) == "self");
                let name = target.map(|target| self.text(target.byte_range()));
                if let Some(name) = name.filter(|name| is_own && !seen.contains(name)) {
                    seen.push(name);
                    lines.push(self.first_row(node, types).indented(INDENT));
                }
                continue;
            }
            let mut cursor = node.walk();
            let children: Vec<_> = node.named_children(&mut cursor).collect();
            waiting.extend(children.into_iter().rev());
        }
        lines
    }

    /// 只写第一行，下面还有的用省略号代替。
    fn first_row(&self, node: Node<'_>, types: &[Range<usize>]) -> CodeLine {
        let (first, last) = (node.start_position().row, node.end_position().row);
        let line = self.code_lines(first..first + 1, types).pop();
        let mut line = line.unwrap_or_default().trimmed();
        if last > first {
            line.text.push('…');
        }
        line
    }

    /// 函数、类的声明，压成一行。
    fn header(&self, definition: Node<'_>, types: &[Range<usize>]) -> CodeLine {
        let body = definition.child_by_field_name("body");
        let end = body.map_or(definition.end_byte(), |body| body.start_byte());
        let kind = SymbolKind::Function;
        let mut joined = CodeLine::default();
        for line in self.signature(definition.start_byte()..end, kind, types) {
            let line = line.trimmed();
            let is_tight = joined.text.is_empty()
                || joined.text.ends_with(['(', '['])
                || line.text.starts_with([')', ']']);
            if !is_tight {
                joined.text.push(' ');
            }
            joined.append(&line);
        }
        joined
    }

    /// 单独写着的一个字符串，说的是它上面的定义。
    fn docstring(&self, node: Node<'_>) -> Option<String> {
        let text = node
            .named_child(0)
            .filter(|text| node.kind() == "expression_statement" && text.kind() == "string")?;
        let text = self.text(text.byte_range());
        let text = text.trim_start_matches(|ch: char| ch.is_ascii_alphabetic());
        let quote = if text.starts_with("\"\"\"") || text.starts_with("'''") {
            3
        } else {
            1
        };
        let text = text.get(quote..text.len().checked_sub(quote)?)?;
        // 第一行紧跟着引号，缩进看后面几行。
        let blank = |line: &str| line.len() - line.trim_start().len();
        let rest = text.lines().skip(1).filter(|line| !line.trim().is_empty());
        let indent = rest.map(blank).min().unwrap_or(0);
        let lines = text.lines().enumerate().map(|(row, line)| match row {
            0 => line.trim(),
            _ => line
                .get(indent.min(blank(line))..)
                .unwrap_or(line)
                .trim_end(),
        });
        let text = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}

/// 定义的名字：`self.x` 是 `x`。
fn name_of(node: Node<'_>) -> Option<Node<'_>> {
    let target = node.child_by_field_name("left");
    match target.filter(|target| target.kind() == "attribute") {
        Some(target) => target.child_by_field_name("attribute"),
        None => node.child_by_field_name("name"),
    }
}

/// 类、别名自己的名字写在哪里。
fn own_name(node: Node<'_>) -> Vec<Range<usize>> {
    let name = node.child_by_field_name("name");
    let name = name.or_else(|| node.child_by_field_name("left"));
    name.map(|name| name.byte_range()).into_iter().collect()
}

fn ellipsis() -> CodeLine {
    CodeLine {
        text: format!("{INDENT}…"),
        ..Default::default()
    }
}
