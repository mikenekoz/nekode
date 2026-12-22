use ropey::Rope;
use std::ops::Deref;
use tree_sitter::Node;

pub(super) fn node_text_trimmed(rope: &Rope, node: Node<'_>) -> Option<String> {
    let text = node_text(rope, node)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

pub(super) fn node_text(rope: &Rope, node: Node<'_>) -> Option<String> {
    if node.end_byte() > rope.len_bytes() {
        return None;
    }
    let start_char = rope.byte_to_char(node.start_byte());
    let end_char = rope.byte_to_char(node.end_byte());
    Some(rope.slice(start_char..end_char).to_string())
}

/// 语法树上的一个节点，连同从根到它的路径。
///
/// `Node::parent` 每次都从根重新找下来。语法有错时，纠错可能把整个文件解析成几千层深的树，
/// 逐层往上找就是层数的平方，所以遍历时把路径记下来。
#[derive(Clone, Copy)]
pub(super) struct NodePath<'t, 'p> {
    node: Node<'t>,
    ancestors: &'p [Node<'t>],
}

impl<'t, 'p> NodePath<'t, 'p> {
    pub(super) fn new(node: Node<'t>, ancestors: &'p [Node<'t>]) -> Self {
        Self { node, ancestors }
    }

    pub(super) fn depth(self) -> usize {
        self.ancestors.len()
    }

    pub(super) fn parent(self) -> Option<Self> {
        let (&node, ancestors) = self.ancestors.split_last()?;
        Some(Self { node, ancestors })
    }
}

impl<'t> Deref for NodePath<'t, '_> {
    type Target = Node<'t>;

    fn deref(&self) -> &Self::Target {
        &self.node
    }
}

pub(super) fn node_is_field(
    parent: NodePath<'_, '_>,
    field_name: &str,
    node: NodePath<'_, '_>,
) -> bool {
    parent
        .child_by_field_name(field_name)
        .is_some_and(|field| same_node(field, *node))
}

/// `node` 在 `ancestor` 名为 `field_name` 的那些子节点里。同一个名字可以有好几个，
/// 例如 `int a = 1, b = 2;` 里的两个 `declarator`。
pub(super) fn node_in_field_subtree(
    ancestor: NodePath<'_, '_>,
    field_name: &str,
    node: NodePath<'_, '_>,
) -> bool {
    let mut cursor = ancestor.walk();
    let mut fields = ancestor.children_by_field_name(field_name, &mut cursor);
    fields.any(|field| covers(field, *node))
}

pub(super) fn covers(outer: Node<'_>, inner: Node<'_>) -> bool {
    outer.start_byte() <= inner.start_byte() && inner.end_byte() <= outer.end_byte()
}

pub(super) fn same_node(left: Node<'_>, right: Node<'_>) -> bool {
    left.byte_range() == right.byte_range()
}

pub(crate) fn is_comment_kind(kind: &str) -> bool {
    kind.contains("comment") && !is_sql_word(kind)
}

pub(crate) fn is_regex_kind(kind: &str) -> bool {
    kind.contains("regex") || kind == "regular_expression"
}

pub(crate) fn is_string_kind(kind: &str) -> bool {
    match kind {
        "char_literal" | "byte_literal" | "quoted_argument" | "bracket_argument" => true,
        // Dockerfile 里没有引号的词，和 `["python", "x.py"]` 整个数组。
        "unquoted_string" | "json_string_array" => false,
        _ => kind.contains("string") && !is_sql_word(kind),
    }
}

/// SQL 的语法里每个关键字都有自己的节点，名字里会碰巧带上 comment、string。
fn is_sql_word(kind: &str) -> bool {
    kind.starts_with("keyword_") || kind == "comment_statement"
}
