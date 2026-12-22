use super::util::{node_is_field, NodePath};
use super::HighlightKind;

pub(super) fn classify(node: NodePath<'_, '_>) -> Option<HighlightKind> {
    match node.kind() {
        "identifier" => classify_identifier(node),
        "true" | "false" => Some(HighlightKind::Boolean),
        "and" | "or" | "not" => Some(HighlightKind::KeywordOperator),
        "function" | "local" | "nil" => Some(HighlightKind::Keyword),
        "if" | "then" | "else" | "elseif" | "for" | "while" | "repeat" | "until" | "do" | "end"
        | "return" | "break" | "goto" | "in" => Some(HighlightKind::KeywordControl),
        _ => None,
    }
}

fn classify_identifier(node: NodePath<'_, '_>) -> Option<HighlightKind> {
    let parent = node.parent()?;
    let is = |field: &str| node_is_field(parent, field, node);
    // `M.run()` 和 `obj:run()`：名字外面还套着一层。
    let is_name_of = |kind: &str| {
        let outer = parent.parent();
        outer.is_some_and(|outer| outer.kind() == kind && node_is_field(outer, "name", parent))
    };
    match parent.kind() {
        "function_call" | "function_declaration" if is("name") => Some(HighlightKind::Function),
        "dot_index_expression" if is("field") => {
            if is_name_of("function_declaration") {
                Some(HighlightKind::Function)
            } else if is_name_of("function_call") {
                Some(HighlightKind::Method)
            } else {
                Some(HighlightKind::Property)
            }
        }
        "method_index_expression" if is("method") => Some(HighlightKind::Method),
        "field" if is("name") => Some(HighlightKind::Property),
        "parameters" => Some(HighlightKind::Parameter),
        "variable_list" => Some(HighlightKind::Variable),
        _ => None,
    }
}
