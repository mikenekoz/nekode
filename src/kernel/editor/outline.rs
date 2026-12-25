//! 从语法树提取当前文件的大纲（函数、类型、标题），不依赖语言服务器。
//!
//! 只往“装着声明的容器”里走（模块、类体、impl 块……），不进函数体，开销随声明数量增长
//! 而不是随文件长度增长。

use super::{EditorTabState, LanguageId};
use ropey::Rope;
use tree_sitter::{Node, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineKind {
    Function,
    Type,
    /// 只起分组作用的容器：模块、命名空间、impl 块。
    Group,
    Heading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub name: String,
    pub kind: OutlineKind,
    pub level: usize,
    pub line: usize,
    /// 最后一行（含）。
    pub end_line: usize,
}

/// 生成代码里可能有上万个声明，侧栏用不上那么多。
const MAX_ITEMS: usize = 5_000;
const MAX_DEPTH: usize = 32;

pub fn outline_for_tab(tab: &EditorTabState) -> Vec<OutlineItem> {
    if tab.is_markdown() {
        return markdown_outline(tab.buffer.rope());
    }
    let Some(syntax) = tab.syntax() else {
        return Vec::new();
    };
    outline_of(syntax.language(), syntax.tree(), tab.buffer.rope())
}

pub(super) fn outline_of(language: LanguageId, tree: &Tree, rope: &Rope) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    collect(language, tree.root_node(), rope, 0, 0, &mut out);
    out
}

/// 光标所在行属于哪一项：包含该行的项里最靠内的一个。
pub fn outline_index_at(items: &[OutlineItem], line: usize) -> Option<usize> {
    let end = items.partition_point(|item| item.line <= line);
    items[..end].iter().rposition(|item| line <= item.end_line)
}

/// 包含该行的各级大纲项，从外到内。
pub fn outline_ancestors_at(items: &[OutlineItem], line: usize) -> Vec<usize> {
    let Some(mut index) = outline_index_at(items, line) else {
        return Vec::new();
    };
    let mut chain = vec![index];
    while let Some(parent) = items[..index]
        .iter()
        .rposition(|item| item.level < items[index].level)
    {
        chain.push(parent);
        index = parent;
    }
    chain.reverse();
    chain
}

enum Visit {
    Item {
        kind: OutlineKind,
        name: Option<String>,
        /// 是否继续找里面的声明。
        descend: bool,
    },
    Descend,
    Skip,
}

fn collect(
    language: LanguageId,
    node: Node<'_>,
    rope: &Rope,
    level: usize,
    depth: usize,
    out: &mut Vec<OutlineItem>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if out.len() >= MAX_ITEMS {
            return;
        }
        match visit(language, child, rope) {
            Visit::Item {
                kind,
                name: Some(name),
                descend,
            } => {
                out.push(OutlineItem {
                    name,
                    kind,
                    level,
                    line: child.start_position().row,
                    end_line: child.end_position().row,
                });
                if descend {
                    collect(language, child, rope, level + 1, depth + 1, out);
                }
            }
            Visit::Descend => collect(language, child, rope, level, depth + 1, out),
            Visit::Item { name: None, .. } | Visit::Skip => {}
        }
    }
}

fn visit(language: LanguageId, node: Node<'_>, rope: &Rope) -> Visit {
    let named = |kind, descend| Visit::Item {
        kind,
        name: field_text(node, "name", rope),
        descend,
    };
    use OutlineKind::{Function, Group, Type};
    match language {
        LanguageId::Rust => match node.kind() {
            "function_item" | "function_signature_item" | "macro_definition" => {
                named(Function, false)
            }
            "struct_item" | "enum_item" | "union_item" | "type_item" => named(Type, false),
            "trait_item" => named(Type, true),
            "mod_item" => named(Group, true),
            "impl_item" => {
                let target = field_text(node, "type", rope);
                let name = match (field_text(node, "trait", rope), target) {
                    (Some(tr), Some(target)) => Some(format!("{tr} for {target}")),
                    (_, target) => target,
                };
                Visit::Item {
                    kind: Group,
                    name,
                    descend: true,
                }
            }
            "declaration_list" => Visit::Descend,
            _ => Visit::Skip,
        },
        LanguageId::Go => match node.kind() {
            "function_declaration" | "method_declaration" => named(Function, false),
            "type_spec" | "type_alias" => named(Type, false),
            "type_declaration" => Visit::Descend,
            _ => Visit::Skip,
        },
        LanguageId::Python => match node.kind() {
            "function_definition" => named(Function, false),
            "class_definition" => named(Type, true),
            "decorated_definition" | "block" => Visit::Descend,
            _ => Visit::Skip,
        },
        LanguageId::JavaScript | LanguageId::Jsx | LanguageId::TypeScript | LanguageId::Tsx => {
            match node.kind() {
                "function_declaration"
                | "generator_function_declaration"
                | "function_signature"
                | "method_definition" => named(Function, false),
                "class_declaration" | "abstract_class_declaration" => named(Type, true),
                "interface_declaration" | "type_alias_declaration" | "enum_declaration" => {
                    named(Type, false)
                }
                "internal_module" | "module" => named(Group, true),
                "variable_declarator" => {
                    let is_function = node.child_by_field_name("value").is_some_and(|value| {
                        matches!(
                            value.kind(),
                            "arrow_function" | "function" | "function_expression"
                        )
                    });
                    if is_function {
                        named(Function, false)
                    } else {
                        Visit::Skip
                    }
                }
                "export_statement"
                | "ambient_declaration"
                | "expression_statement"
                | "lexical_declaration"
                | "variable_declaration"
                | "class_body"
                | "statement_block" => Visit::Descend,
                _ => Visit::Skip,
            }
        }
        LanguageId::C | LanguageId::Cpp | LanguageId::Cuda => match node.kind() {
            "function_definition" => Visit::Item {
                kind: Function,
                name: declarator_name(node, rope),
                descend: false,
            },
            // 类里只有声明、没有函数体的方法；普通字段没有函数声明符，不算。
            "field_declaration" => match function_declarator(node) {
                Some(_) => Visit::Item {
                    kind: Function,
                    name: declarator_name(node, rope),
                    descend: false,
                },
                None => Visit::Descend,
            },
            "struct_specifier" | "union_specifier" | "class_specifier" | "enum_specifier" => {
                // 没有体的是引用（`struct Foo x;`），不是定义。
                if node.child_by_field_name("body").is_some() {
                    named(Type, true)
                } else {
                    Visit::Skip
                }
            }
            "type_definition" => {
                let anonymous = node.child_by_field_name("type").is_some_and(|ty| {
                    ty.child_by_field_name("body").is_some()
                        && ty.child_by_field_name("name").is_none()
                });
                if anonymous {
                    Visit::Item {
                        kind: Type,
                        name: field_text(node, "declarator", rope),
                        descend: false,
                    }
                } else {
                    Visit::Descend
                }
            }
            "namespace_definition" => Visit::Item {
                kind: Group,
                name: field_text(node, "name", rope).or_else(|| Some("(anonymous)".into())),
                descend: true,
            },
            "template_declaration"
            | "linkage_specification"
            | "declaration_list"
            | "field_declaration_list"
            | "declaration"
            | "preproc_ifdef"
            | "preproc_if"
            | "preproc_else"
            | "preproc_elif" => Visit::Descend,
            _ => Visit::Skip,
        },
        LanguageId::Java => match node.kind() {
            "method_declaration" | "constructor_declaration" => named(Function, false),
            "class_declaration"
            | "interface_declaration"
            | "enum_declaration"
            | "record_declaration"
            | "annotation_type_declaration" => named(Type, true),
            "class_body" | "interface_body" | "enum_body" | "enum_body_declarations" => {
                Visit::Descend
            }
            _ => Visit::Skip,
        },
        LanguageId::Lua => match node.kind() {
            "function_declaration" => named(Function, false),
            _ => Visit::Skip,
        },
        LanguageId::CMake => match node.kind() {
            // 名字是 `function(...)` 的第一个参数。
            "function_def" | "macro_def" => Visit::Item {
                kind: Function,
                name: named_descendant(node, &[0, 1, 0]).and_then(|name| node_text(name, rope)),
                descend: false,
            },
            "if_condition" | "body" => Visit::Descend,
            _ => Visit::Skip,
        },
        LanguageId::Make => match node.kind() {
            "rule" => Visit::Item {
                kind: Function,
                name: named_descendant(node, &[0])
                    .and_then(|targets| node_text(targets, rope))
                    .filter(|name| !name.starts_with('.')),
                descend: false,
            },
            "conditional" => Visit::Descend,
            _ => Visit::Skip,
        },
        LanguageId::Dockerfile => match node.kind() {
            // 一个构建阶段，没起名字就用镜像名。
            "from_instruction" => Visit::Item {
                kind: Group,
                name: field_text(node, "as", rope)
                    .or_else(|| node_text(named_descendant(node, &[0])?, rope)),
                descend: false,
            },
            _ => Visit::Skip,
        },
        _ => Visit::Skip,
    }
}

/// 从 `node` 往下，每一层取第几个有名字的子节点。
fn named_descendant<'t>(node: Node<'t>, path: &[u32]) -> Option<Node<'t>> {
    let mut path = path.iter();
    path.try_fold(node, |node, &index| node.named_child(index))
}

fn field_text(node: Node<'_>, field: &str, rope: &Rope) -> Option<String> {
    node_text(node.child_by_field_name(field)?, rope)
}

/// 节点原文，压成一行；C++ 的模板参数、Rust 的泛型可能跨行书写。
fn node_text(node: Node<'_>, rope: &Rope) -> Option<String> {
    let text = rope.get_byte_slice(node.byte_range())?.to_string();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// 沿 declarator 链找到函数声明符：`static int *foo(int a)` 里 `foo` 外面套着指针声明符。
pub(super) fn function_declarator<'t>(node: Node<'t>) -> Option<Node<'t>> {
    let mut node = node.child_by_field_name("declarator")?;
    for _ in 0..MAX_DEPTH {
        if node.kind() == "function_declarator" {
            return Some(node);
        }
        node = node
            .child_by_field_name("declarator")
            .or_else(|| node.named_child(0))?;
    }
    None
}

fn declarator_name(node: Node<'_>, rope: &Rope) -> Option<String> {
    field_text(function_declarator(node)?, "declarator", rope)
}

fn markdown_outline(rope: &Rope) -> Vec<OutlineItem> {
    let mut out: Vec<OutlineItem> = Vec::new();
    // 还没遇到下一个同级标题的那些，由浅到深。
    let mut open: Vec<usize> = Vec::new();
    let mut fence: Option<char> = None;
    for (line, text) in rope.lines().enumerate() {
        // 绝大多数行是正文，先看首字符，不为它们分配字符串。
        let Some(first) = text.chars().find(|ch| *ch != ' ') else {
            continue;
        };
        if !matches!(first, '#' | '`' | '~') {
            continue;
        }
        let text = text.to_string();
        let text = text.trim();
        if text.starts_with("```") || text.starts_with("~~~") {
            fence = match fence {
                None => Some(first),
                Some(open) if open == first => None,
                open => open,
            };
            continue;
        }
        if fence.is_some() || first != '#' {
            continue;
        }
        let level = text.chars().take_while(|ch| *ch == '#').count();
        let Some(name) = text[level..].strip_prefix(' ') else {
            continue;
        };
        if level > 6 || out.len() >= MAX_ITEMS {
            continue;
        }
        // 同级或更深的标题到此为止。
        while let Some(&index) = open.last() {
            if out[index].level + 1 < level {
                break;
            }
            out[index].end_line = line - 1;
            open.pop();
        }
        open.push(out.len());
        out.push(OutlineItem {
            name: name.trim().trim_end_matches('#').trim_end().to_string(),
            kind: OutlineKind::Heading,
            level: level - 1,
            line,
            end_line: usize::MAX,
        });
    }
    out
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/outline.rs"]
mod tests;
