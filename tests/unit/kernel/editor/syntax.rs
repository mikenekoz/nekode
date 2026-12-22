use super::highlight::normalize_overlapping_highlight_spans;
use super::*;
use ropey::Rope;
use std::path::Path;

fn highlight_lines(
    doc: &SyntaxDocument,
    rope: &Rope,
    start_line: usize,
    end_line_exclusive: usize,
) -> Vec<Vec<HighlightSpan>> {
    let lines = start_line..end_line_exclusive;
    let whole = |_| 0..usize::MAX;
    super::highlight_lines(doc.language(), doc.trees(), rope, lines, whole)
}

fn highlight_snippet(language: LanguageId, text: &str) -> Vec<Vec<HighlightSpan>> {
    let text = Rope::from_str(text);
    let lines = 0..text.len_lines();
    CodeSnippet::new(language, text).highlight(lines)
}

fn insert(doc: &mut SyntaxDocument, rope: &mut Rope, start: usize, text: &str) {
    let change = TextChange {
        start,
        deleted: "".into(),
        inserted: text.into(),
    };
    change.apply(rope);
    doc.apply_changes(rope, &[change]);
}

/// 这一行的第 `byte` 个字节是什么颜色。
fn kind_at(line: &[HighlightSpan], byte: usize) -> Option<HighlightKind> {
    let span = line
        .iter()
        .find(|span| span.start <= byte && byte < span.end)?;
    Some(span.kind)
}

#[test]
fn test_highlight_comment_range_rust() {
    let rope = Rope::from_str("fn main() { // hi\n}\n");
    let doc = SyntaxDocument::for_path(Path::new("test.rs"), &rope).expect("rust syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    assert_eq!(spans.len(), 1);

    let line = "fn main() { // hi";
    let idx = line.find("//").unwrap();

    assert_eq!(kind_at(&spans[0], idx), Some(HighlightKind::Comment));
}

#[test]
fn test_highlight_rust_macro_string_prefers_string_over_macro() {
    let src = "fn main() {\n    tracing::info!(settings_path = %path.display(), \"settings ready\");\n}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.rs"), &rope).expect("rust syntax");

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "    tracing::info!(settings_path = %path.display(), \"settings ready\");";
    let in_string = line.find("settings ready").unwrap();

    assert_eq!(kind_at(&spans[0], in_string), Some(HighlightKind::String));

    assert_ne!(kind_at(&spans[0], in_string), Some(HighlightKind::Macro));

    let mut cursor = 0usize;
    while cursor < spans[0].len() && spans[0][cursor].end <= in_string {
        cursor += 1;
    }
    let chosen_kind = spans[0]
        .get(cursor)
        .filter(|span| span.start <= in_string && in_string < span.end)
        .map(|span| span.kind);

    assert_eq!(chosen_kind, Some(HighlightKind::String));
}

#[test]
fn test_highlight_rust_richer_symbols() {
    let src = r#"struct User { name: String }
impl User {
    fn greet(&self, other: &str) -> String {
        self.name.clone()
    }
}

fn main() {
    let user = User { name: String::from("x") };
    user.greet("y");
}
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.rs"), &rope).expect("rust syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "struct User { name: String }";
    let idx_field_name = line.find("name").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_field_name),
        Some(HighlightKind::Property)
    );

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "    fn greet(&self, other: &str) -> String {";
    let idx_param_other = line.find("other").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_param_other),
        Some(HighlightKind::Parameter)
    );

    let spans = highlight_lines(&doc, &rope, 3, 4);
    let line = "        self.name.clone()";
    let idx_prop_name = line.find("name").unwrap();
    let idx_method_clone = line.find("clone").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_prop_name),
        Some(HighlightKind::Property)
    );
    assert_eq!(
        kind_at(&spans[0], idx_method_clone),
        Some(HighlightKind::Method)
    );

    let spans = highlight_lines(&doc, &rope, 9, 10);
    let line = "    user.greet(\"y\");";
    let idx_method_call = line.find("greet").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_method_call),
        Some(HighlightKind::Method)
    );
}

#[test]
fn test_highlight_go_comment_string_keyword_and_in_string_or_comment() {
    let src = "package main\n// hi\nfunc main() { println(\"x\") }\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.go"), &rope).expect("go syntax");

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "// hi";
    let idx = line.find("//").unwrap();
    assert_eq!(kind_at(&spans[0], idx), Some(HighlightKind::Comment));

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "func main() { println(\"x\") }";
    let idx_func = line.find("func").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;
    assert_eq!(kind_at(&spans[0], idx_func), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));

    let in_comment = src.find("// hi").unwrap() + 3;
    assert!(doc.is_in_string_or_comment(in_comment));
    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
    let in_code = src.find("package").unwrap();
    assert!(!doc.is_in_string_or_comment(in_code));
}

#[test]
fn test_highlight_go_import_string_updates_after_incremental_edit_single_line() {
    let src = "package main\nimport()\nfunc main() {}\n";
    let mut rope = Rope::from_str(src);
    let mut doc = SyntaxDocument::for_path(Path::new("test.go"), &rope).expect("go syntax");

    let before = highlight_lines(&doc, &rope, 1, 2);
    assert_eq!(before.len(), 1);
    assert!(!before[0].iter().any(|s| s.kind == HighlightKind::String));

    let insert_at = src.find("import(").unwrap() + "import(".len();
    insert(&mut doc, &mut rope, insert_at, "\"fmt\"");

    let after = highlight_lines(&doc, &rope, 1, 2);
    let line = rope.line(1).to_string();
    let idx = line.find("fmt").unwrap();
    assert_eq!(kind_at(&after[0], idx), Some(HighlightKind::String));
}

#[test]
fn test_highlight_go_import_string_updates_after_incremental_edit_multiline_block() {
    let src = "package main\nimport(\n)\nfunc main() {}\n";
    let mut rope = Rope::from_str(src);
    let mut doc = SyntaxDocument::for_path(Path::new("test.go"), &rope).expect("go syntax");

    let insert_at = src.find("import(\n").unwrap() + "import(\n".len();
    insert(&mut doc, &mut rope, insert_at, "\t\"fmt\"\n");

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = rope.line(2).to_string();
    let idx = line.find("fmt").unwrap();
    assert_eq!(kind_at(&spans[0], idx), Some(HighlightKind::String));
}

#[test]
fn test_highlight_go_richer_symbols() {
    let src = "package main\ntype Counter struct { value int }\nfunc add(x int, y int) int { return x + y }\nfunc (c *Counter) Inc(delta int) int { return c.value + delta }\nfunc Map[T any](x T) T { return x }\nfunc main() {\n    c := &Counter{value: 1}\n    n := add(1, 2)\n    m := c.Inc(n)\n    println(m)\n}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.go"), &rope).expect("go syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "package main";
    let idx_package_name = line.find("main").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_package_name),
        Some(HighlightKind::Attribute)
    );

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "type Counter struct { value int }";
    let idx_type_name = line.find("Counter").unwrap();
    let idx_field_name = line.find("value").unwrap();
    assert_eq!(kind_at(&spans[0], idx_type_name), Some(HighlightKind::Type));
    assert_eq!(
        kind_at(&spans[0], idx_field_name),
        Some(HighlightKind::Property)
    );

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "func add(x int, y int) int { return x + y }";
    let idx_function_name = line.find("add").unwrap();
    let idx_param_x = line.find("x").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_function_name),
        Some(HighlightKind::Function)
    );
    assert_eq!(
        kind_at(&spans[0], idx_param_x),
        Some(HighlightKind::Parameter)
    );

    let spans = highlight_lines(&doc, &rope, 3, 4);
    let line = "func (c *Counter) Inc(delta int) int { return c.value + delta }";
    let idx_method_name = line.find("Inc").unwrap();
    let idx_param_delta = line.find("delta").unwrap();
    let idx_member_value = line.find("value").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_method_name),
        Some(HighlightKind::Function)
    );
    assert_eq!(
        kind_at(&spans[0], idx_param_delta),
        Some(HighlightKind::Parameter)
    );
    assert_eq!(
        kind_at(&spans[0], idx_member_value),
        Some(HighlightKind::Property)
    );

    let spans = highlight_lines(&doc, &rope, 4, 5);
    let line = "func Map[T any](x T) T { return x }";
    let idx_type_param = line.find("[T").unwrap() + 1;
    assert_eq!(
        kind_at(&spans[0], idx_type_param),
        Some(HighlightKind::Type)
    );

    let spans = highlight_lines(&doc, &rope, 8, 9);
    let line = "    m := c.Inc(n)";
    let idx_call_method = line.find("Inc").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_call_method),
        Some(HighlightKind::Method)
    );

    let spans = highlight_lines(&doc, &rope, 9, 10);
    let line = "    println(m)";
    let idx_builtin_call = line.find("println").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_builtin_call),
        Some(HighlightKind::Function)
    );
}

#[test]
fn test_highlight_go_label_name_as_attribute() {
    let src = "package main\nfunc f() {\nlabel:\n    goto label\n}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.go"), &rope).expect("go syntax");

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "label:";
    let idx_label_def = line.find("label").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_label_def),
        Some(HighlightKind::Attribute)
    );

    let spans = highlight_lines(&doc, &rope, 3, 4);
    let line = "    goto label";
    let idx_label_ref = line.rfind("label").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_label_ref),
        Some(HighlightKind::Attribute)
    );
}

#[test]
fn test_highlight_python_comment_string_keyword_and_in_string_or_comment() {
    let src = "# hi\ndef f():\n    return \"x\"\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.py"), &rope).expect("python syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "# hi";
    let idx = line.find('#').unwrap();
    assert_eq!(kind_at(&spans[0], idx), Some(HighlightKind::Comment));

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "def f():";
    let idx_def = line.find("def").unwrap();
    assert_eq!(kind_at(&spans[0], idx_def), Some(HighlightKind::Keyword));

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "    return \"x\"";
    let idx_return = line.find("return").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;
    assert_eq!(
        kind_at(&spans[0], idx_return),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));

    let in_comment = src.find("# hi").unwrap() + 2;
    assert!(doc.is_in_string_or_comment(in_comment));
    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
    let in_code = src.find("def").unwrap();
    assert!(!doc.is_in_string_or_comment(in_code));
}

#[test]
fn test_highlight_python_richer_symbols() {
    let src = r#"class User:
    def greet(self, name: str) -> str:
        return f"hi {name}"

def use(value):
    user = User()
    result = user.greet(name=value)
    if (alias := result):
        return alias
    return result
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.py"), &rope).expect("python syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "class User:";
    let idx_class_name = line.find("User").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_class_name),
        Some(HighlightKind::Type)
    );

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "    def greet(self, name: str) -> str:";
    let idx_method_name = line.find("greet").unwrap();
    let idx_self = line.find("self").unwrap();
    let idx_param_name = line.find("name").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_method_name),
        Some(HighlightKind::Function)
    );
    assert_eq!(kind_at(&spans[0], idx_self), Some(HighlightKind::Parameter));
    assert_eq!(
        kind_at(&spans[0], idx_param_name),
        Some(HighlightKind::Parameter)
    );

    let spans = highlight_lines(&doc, &rope, 4, 5);
    let line = "def use(value):";
    let idx_function_name = line.find("use").unwrap();
    let idx_param_value = line.find("value").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_function_name),
        Some(HighlightKind::Function)
    );
    assert_eq!(
        kind_at(&spans[0], idx_param_value),
        Some(HighlightKind::Parameter)
    );

    let spans = highlight_lines(&doc, &rope, 5, 6);
    let line = "    user = User()";
    let idx_local_var = line.find("user").unwrap();
    let idx_constructor = line.find("User").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_local_var),
        Some(HighlightKind::Variable)
    );
    assert_eq!(
        kind_at(&spans[0], idx_constructor),
        Some(HighlightKind::Type)
    );

    let spans = highlight_lines(&doc, &rope, 6, 7);
    let line = "    result = user.greet(name=value)";
    let idx_result = line.find("result").unwrap();
    let idx_method_call = line.find("greet").unwrap();
    let idx_keyword_arg = line.find("name").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_result),
        Some(HighlightKind::Variable)
    );
    assert_eq!(
        kind_at(&spans[0], idx_method_call),
        Some(HighlightKind::Method)
    );
    assert_eq!(
        kind_at(&spans[0], idx_keyword_arg),
        Some(HighlightKind::Variable)
    );

    let spans = highlight_lines(&doc, &rope, 7, 8);
    let line = "    if (alias := result):";
    let idx_if = line.find("if").unwrap();
    let idx_alias = line.find("alias").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_if),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(kind_at(&spans[0], idx_alias), Some(HighlightKind::Variable));
}

#[test]
fn test_highlight_python_constant_and_regex_heuristics() {
    let src = r#"import re

MAX_RETRIES = 3
user = User()
matcher = re.compile(r"[A-Z_]+")
found = re.search("[0-9]+", text)
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.py"), &rope).expect("python syntax");

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "MAX_RETRIES = 3";
    let idx_constant = line.find("MAX_RETRIES").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_constant),
        Some(HighlightKind::Constant)
    );

    let spans = highlight_lines(&doc, &rope, 3, 4);
    let line = "user = User()";
    let idx_constructor = line.find("User").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_constructor),
        Some(HighlightKind::Type)
    );

    let spans = highlight_lines(&doc, &rope, 4, 5);
    let line = "matcher = re.compile(r\"[A-Z_]+\")";
    let idx_regex = line.find("[A-Z_]+").unwrap();
    assert_eq!(kind_at(&spans[0], idx_regex), Some(HighlightKind::Regex));

    let spans = highlight_lines(&doc, &rope, 5, 6);
    let line = "found = re.search(\"[0-9]+\", text)";
    let idx_regex = line.find("[0-9]+").unwrap();
    assert_eq!(kind_at(&spans[0], idx_regex), Some(HighlightKind::Regex));
}

#[test]
fn test_highlight_python_boolean_keyword_operator_and_builtin_types() {
    let src = r#"def f(value: int) -> bool:
    return True and (value in (1, 2)) and (value is not None)
    return False
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.py"), &rope).expect("python syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "def f(value: int) -> bool:";
    let idx_int = line.find("int").unwrap();
    let idx_bool = line.find("bool").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_int),
        Some(HighlightKind::TypeBuiltin)
    );
    assert_eq!(
        kind_at(&spans[0], idx_bool),
        Some(HighlightKind::TypeBuiltin)
    );

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "    return True and (value in (1, 2)) and (value is not None)";
    let idx_true = line.find("True").unwrap();
    let idx_and = line.find("and").unwrap();
    let idx_in = line.find("in").unwrap();
    let idx_is = line.rfind("is").unwrap();
    let idx_not = line.rfind("not").unwrap();
    assert_eq!(kind_at(&spans[0], idx_true), Some(HighlightKind::Boolean));
    assert_eq!(
        kind_at(&spans[0], idx_and),
        Some(HighlightKind::KeywordOperator)
    );
    assert_eq!(
        kind_at(&spans[0], idx_in),
        Some(HighlightKind::KeywordOperator)
    );
    assert_eq!(
        kind_at(&spans[0], idx_is),
        Some(HighlightKind::KeywordOperator)
    );
    assert_eq!(
        kind_at(&spans[0], idx_not),
        Some(HighlightKind::KeywordOperator)
    );

    let spans = highlight_lines(&doc, &rope, 2, 3);
    let line = "    return False";
    let idx_false = line.find("False").unwrap();
    assert_eq!(kind_at(&spans[0], idx_false), Some(HighlightKind::Boolean));
}

#[test]
fn test_highlight_javascript_comment_string_keyword_and_in_string_or_comment() {
    let src = "function f() { return \"x\" } // hi\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.js"), &rope).expect("js syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "function f() { return \"x\" } // hi";
    let idx_func = line.find("function").unwrap();
    let idx_return = line.find("return").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;
    let idx_comment = line.find("//").unwrap();

    assert_eq!(kind_at(&spans[0], idx_func), Some(HighlightKind::Keyword));
    assert_eq!(
        kind_at(&spans[0], idx_return),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));
    assert_eq!(
        kind_at(&spans[0], idx_comment),
        Some(HighlightKind::Comment)
    );

    let in_comment = src.find("// hi").unwrap() + 3;
    assert!(doc.is_in_string_or_comment(in_comment));
    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
    let in_code = src.find("function").unwrap();
    assert!(!doc.is_in_string_or_comment(in_code));
}

#[test]
fn test_highlight_javascript_richer_symbols() {
    let src = r#"class Counter {
  inc(delta) { return this.value + delta; }
}
const c = new Counter();
c.inc(2);
c.value;
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.js"), &rope).expect("js syntax");

    let spans = highlight_lines(&doc, &rope, 1, 2);
    let line = "  inc(delta) { return this.value + delta; }";
    let idx_param_delta = line.find("delta").unwrap();
    let idx_prop_value = line.find("value").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_param_delta),
        Some(HighlightKind::Parameter)
    );
    assert_eq!(
        kind_at(&spans[0], idx_prop_value),
        Some(HighlightKind::Property)
    );

    let spans = highlight_lines(&doc, &rope, 4, 5);
    let line = "c.inc(2);";
    let idx_method_call = line.find("inc").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_method_call),
        Some(HighlightKind::Method)
    );

    let spans = highlight_lines(&doc, &rope, 5, 6);
    let line = "c.value;";
    let idx_prop_access = line.find("value").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_prop_access),
        Some(HighlightKind::Property)
    );
}

#[test]
fn test_highlight_jsx_string_and_in_string_or_comment() {
    let src = "const x = <div>{\"x\"}</div>\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.jsx"), &rope).expect("jsx syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "const x = <div>{\"x\"}</div>";
    let idx_const = line.find("const").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;

    assert_eq!(kind_at(&spans[0], idx_const), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));

    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
    let in_code = src.find("const").unwrap();
    assert!(!doc.is_in_string_or_comment(in_code));
}

#[test]
fn test_highlight_tsx_string_and_in_string_or_comment() {
    let src = "const x = <div>{\"x\"}</div>\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.tsx"), &rope).expect("tsx syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "const x = <div>{\"x\"}</div>";
    let idx_const = line.find("const").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;

    assert_eq!(kind_at(&spans[0], idx_const), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));

    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
    let in_code = src.find("const").unwrap();
    assert!(!doc.is_in_string_or_comment(in_code));
}

#[test]
fn test_highlight_c_comment_string_keyword_and_in_string_or_comment() {
    let src = "int main() { const char* s = \"x\"; } // hi\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.c"), &rope).expect("c syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "int main() { const char* s = \"x\"; } // hi";
    let idx_const = line.find("const").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;
    let idx_comment = line.find("//").unwrap();

    assert_eq!(kind_at(&spans[0], idx_const), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));
    assert_eq!(
        kind_at(&spans[0], idx_comment),
        Some(HighlightKind::Comment)
    );

    let in_comment = src.find("// hi").unwrap() + 3;
    assert!(doc.is_in_string_or_comment(in_comment));
    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
}

#[test]
fn test_highlight_c_keyword_control() {
    let src = "int main() { if (1) { return 0; } goto done; done: return 1; }\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.c"), &rope).expect("c syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "int main() { if (1) { return 0; } goto done; done: return 1; }";
    let idx_if = line.find("if").unwrap();
    let idx_return = line.find("return").unwrap();
    let idx_goto = line.find("goto").unwrap();

    assert_eq!(
        kind_at(&spans[0], idx_if),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(
        kind_at(&spans[0], idx_return),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(
        kind_at(&spans[0], idx_goto),
        Some(HighlightKind::KeywordControl)
    );
}

#[test]
fn test_highlight_c_preprocessor_include_keyword() {
    let src = "#include <stdio.h>\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.c"), &rope).expect("c syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let idx_include = src.find("include").unwrap();
    let covering = spans[0]
        .iter()
        .find(|s| s.start <= idx_include && idx_include < s.end);

    assert!(
        covering.is_some_and(|s| s.kind == HighlightKind::Macro),
        "expected a Macro span covering `include`, got: {:?}",
        spans[0]
    );
}

#[test]
fn test_highlight_c_bare_preprocessor_marker() {
    let src = "#\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.c"), &rope).expect("c syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let covering = spans[0].iter().find(|s| s.start == 0 && 0 < s.end);

    assert!(
        covering.is_some_and(|s| s.kind == HighlightKind::Macro),
        "expected a Macro span covering `#`, got: {:?}",
        spans[0]
    );
}

#[test]
fn test_highlight_c_structured_names() {
    let src = "\
typedef struct {\n\
    int count;\n\
} Config;\n\
\n\
static int process(const Config *cfg) {\n\
    int value = cfg->count;\n\
    return process(cfg);\n\
}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.c"), &rope).expect("c syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());
    let lines: Vec<&str> = src.lines().collect();

    let line_field = lines[1];
    let idx_field = line_field.find("count").unwrap();
    assert_eq!(kind_at(&spans[1], idx_field), Some(HighlightKind::Property));

    let line_fn = lines[4];
    let idx_process = line_fn.find("process").unwrap();
    let idx_cfg = line_fn.find("cfg").unwrap();
    assert_eq!(
        kind_at(&spans[4], idx_process),
        Some(HighlightKind::Function)
    );
    assert_eq!(kind_at(&spans[4], idx_cfg), Some(HighlightKind::Parameter));

    let line_var = lines[5];
    let idx_value = line_var.find("value").unwrap();
    let idx_count = line_var.find("count").unwrap();
    assert_eq!(kind_at(&spans[5], idx_value), Some(HighlightKind::Variable));
    assert_eq!(kind_at(&spans[5], idx_count), Some(HighlightKind::Property));

    let line_call = lines[6];
    let idx_call = line_call.find("process").unwrap();
    assert_eq!(kind_at(&spans[6], idx_call), Some(HighlightKind::Function));
}

#[test]
fn test_highlight_cpp_comment_string_keyword_and_in_string_or_comment() {
    let src = "class A { public: bool ok = true; };\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.cpp"), &rope).expect("cpp syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "class A { public: bool ok = true; };";
    let idx_class = line.find("class").unwrap();
    let idx_public = line.find("public").unwrap();
    let idx_true = line.find("true").unwrap();

    assert_eq!(kind_at(&spans[0], idx_class), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_public), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_true), Some(HighlightKind::Keyword));
}

#[test]
fn test_highlight_cpp_structured_names_and_keyword_control() {
    let src = "\
namespace app {\n\
class Config {\n\
public:\n\
    int count;\n\
};\n\
\n\
int process(Config& cfg) {\n\
    if (cfg.count > 0) {\n\
        cfg.count = std::to_string(cfg.count).size();\n\
        return cfg.count;\n\
    }\n\
    return 0;\n\
}\n\
}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.cpp"), &rope).expect("cpp syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());
    let lines: Vec<&str> = src.lines().collect();

    let line_namespace = lines[0];
    let idx_app = line_namespace.find("app").unwrap();
    assert_eq!(kind_at(&spans[0], idx_app), Some(HighlightKind::Namespace));

    let line_field = lines[3];
    let idx_field = line_field.find("count").unwrap();
    assert_eq!(kind_at(&spans[3], idx_field), Some(HighlightKind::Property));

    let line_fn = lines[6];
    let idx_process = line_fn.find("process").unwrap();
    let idx_cfg = line_fn.find("cfg").unwrap();
    assert_eq!(
        kind_at(&spans[6], idx_process),
        Some(HighlightKind::Function)
    );
    assert_eq!(kind_at(&spans[6], idx_cfg), Some(HighlightKind::Parameter));

    let line_if = lines[7];
    let idx_if = line_if.find("if").unwrap();
    let idx_prop = line_if.find("count").unwrap();
    assert_eq!(
        kind_at(&spans[7], idx_if),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(kind_at(&spans[7], idx_prop), Some(HighlightKind::Property));

    let line_call = lines[8];
    let idx_std = line_call.find("std").unwrap();
    let idx_to_string = line_call.find("to_string").unwrap();
    let idx_count = line_call.find("count").unwrap();
    assert_eq!(kind_at(&spans[8], idx_std), Some(HighlightKind::Namespace));
    assert_eq!(
        kind_at(&spans[8], idx_to_string),
        Some(HighlightKind::Function)
    );
    assert_eq!(kind_at(&spans[8], idx_count), Some(HighlightKind::Property));

    let line_return = lines[9];
    let idx_return = line_return.find("return").unwrap();
    assert_eq!(
        kind_at(&spans[9], idx_return),
        Some(HighlightKind::KeywordControl)
    );
}

#[test]
fn test_highlight_cpp_subscript_base_identifier_in_incomplete_assignment() {
    let src = "\
void f() {\n\
    left[]\n\
    left[0] = \n\
}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.cpp"), &rope).expect("cpp syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    let line_subscript = rope.line(1).to_string();
    let line_subscript = line_subscript.trim_end_matches(['\n', '\r']);
    let idx_subscript = line_subscript.find("left").unwrap();
    assert_eq!(
        kind_at(&spans[1], idx_subscript),
        Some(HighlightKind::Variable)
    );

    let line_assignment = rope.line(2).to_string();
    let line_assignment = line_assignment.trim_end_matches(['\n', '\r']);
    let idx_assignment = line_assignment.find("left").unwrap();
    assert_eq!(
        kind_at(&spans[2], idx_assignment),
        Some(HighlightKind::Variable)
    );
}

#[test]
fn test_highlight_cpp_multi_declarator_all_names_highlighted() {
    // 一行声明多个 declarator 时，除第一个外都应被高亮为 Variable。
    let src = "int BM = 128, BN = 128, BK = 16;\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.cpp"), &rope).expect("cpp syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());
    let line = src.lines().next().unwrap();

    for name in ["BM", "BN", "BK"] {
        let idx = line.find(name).unwrap();
        assert_eq!(kind_at(&spans[0], idx), Some(HighlightKind::Variable));
    }
}

#[test]
fn test_highlight_cpp_restrict_qualifier_is_keyword() {
    // GNU 的 __restrict__ / __restrict 是类型限定符（type_qualifier 节点），
    // 应当像 const 一样被高亮为 Keyword，而不是因拼写不在关键字表里就漏色。
    let src = "void f(const float *__restrict__ wpe);\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.cpp"), &rope).expect("cpp syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "void f(const float *__restrict__ wpe);";
    let idx_const = line.find("const").unwrap();
    let idx_restrict = line.find("__restrict__").unwrap();

    // 基线：const 一直就会被高亮（确保整行能正常解析）。
    assert_eq!(kind_at(&spans[0], idx_const), Some(HighlightKind::Keyword));
    // 回归点：__restrict__ 也应被高亮为 Keyword。
    assert_eq!(
        kind_at(&spans[0], idx_restrict),
        Some(HighlightKind::Keyword)
    );
}

#[test]
fn test_highlight_header_defaults_to_cpp() {
    let src = "class A {};\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.h"), &rope).expect("h syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "class A {};";
    let idx_class = line.find("class").unwrap();

    assert_eq!(kind_at(&spans[0], idx_class), Some(HighlightKind::Keyword));
}

#[test]
fn test_highlight_java_comment_string_keyword_and_in_string_or_comment() {
    let src = "public class A { String s = \"x\"; } // hi\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("Test.java"), &rope).expect("java syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let line = "public class A { String s = \"x\"; } // hi";
    let idx_public = line.find("public").unwrap();
    let idx_class = line.find("class").unwrap();
    let idx_str = line.find("\"x\"").unwrap() + 1;
    let idx_comment = line.find("//").unwrap();

    assert_eq!(kind_at(&spans[0], idx_public), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_class), Some(HighlightKind::Keyword));
    assert_eq!(kind_at(&spans[0], idx_str), Some(HighlightKind::String));
    assert_eq!(
        kind_at(&spans[0], idx_comment),
        Some(HighlightKind::Comment)
    );

    let in_comment = src.find("// hi").unwrap() + 3;
    assert!(doc.is_in_string_or_comment(in_comment));
    let in_string = src.find("\"x\"").unwrap() + 1;
    assert!(doc.is_in_string_or_comment(in_string));
}

#[test]
fn test_normalize_overlapping_highlight_spans_stable_tiebreak_by_seq() {
    let first = normalize_overlapping_highlight_spans(
        vec![
            AbsHighlightSpan {
                start: 3,
                end: 11,
                kind: HighlightKind::Keyword,
                depth: 4,
            },
            AbsHighlightSpan {
                start: 3,
                end: 11,
                kind: HighlightKind::String,
                depth: 4,
            },
        ],
        0,
        20,
    );
    assert_eq!(
        first,
        vec![AbsHighlightSpan {
            start: 3,
            end: 11,
            kind: HighlightKind::Keyword,
            depth: 4,
        }]
    );

    let second = normalize_overlapping_highlight_spans(
        vec![
            AbsHighlightSpan {
                start: 3,
                end: 11,
                kind: HighlightKind::String,
                depth: 4,
            },
            AbsHighlightSpan {
                start: 3,
                end: 11,
                kind: HighlightKind::Keyword,
                depth: 4,
            },
        ],
        0,
        20,
    );
    assert_eq!(
        second,
        vec![AbsHighlightSpan {
            start: 3,
            end: 11,
            kind: HighlightKind::String,
            depth: 4,
        }]
    );
}

#[test]
fn test_normalize_overlapping_highlight_spans_priority_uses_original_bounds() {
    let spans = normalize_overlapping_highlight_spans(
        vec![
            AbsHighlightSpan {
                start: 0,
                end: 3,
                kind: HighlightKind::Keyword,
                depth: 2,
            },
            AbsHighlightSpan {
                start: 2,
                end: 4,
                kind: HighlightKind::String,
                depth: 2,
            },
        ],
        2,
        3,
    );

    assert_eq!(
        spans,
        vec![AbsHighlightSpan {
            start: 2,
            end: 3,
            kind: HighlightKind::String,
            depth: 2,
        }]
    );
}

#[test]
fn test_highlight_line_spans_are_sorted_and_non_overlapping() {
    let src = r#"fn main() {
    let v = format!("item-{}", 42);
    tracing::info!("done {}", v);
}
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("ordered.rs"), &rope).expect("rust syntax");

    let lines = highlight_lines(&doc, &rope, 0, rope.len_lines());
    for (line_index, line) in lines.iter().enumerate() {
        let line_len = rope.line(line_index).len_bytes();
        for span in line {
            assert!(span.start < span.end);
            assert!(span.end <= line_len);
        }
        for pair in line.windows(2) {
            let left = pair[0];
            let right = pair[1];
            assert!(left.start <= right.start);
            assert!(left.end <= right.start);
        }
    }
}

#[test]
fn test_rust_incremental_parse_recognizes_use_keyword_without_full_reparse() {
    let mut rope = Rope::from_str("");
    let mut doc =
        SyntaxDocument::for_path(Path::new("incremental_use.rs"), &rope).expect("rust syntax");

    for (cursor, ch) in "use crossterm".chars().enumerate() {
        insert(&mut doc, &mut rope, cursor, &ch.to_string());
    }

    let src = rope.to_string();
    let use_start = src.find("use").expect("use token byte start");
    let use_end = use_start + "use".len();

    let spans_incremental = highlight_lines(&doc, &rope, 0, 1);
    assert_eq!(
        kind_at(&spans_incremental[0], use_start),
        Some(HighlightKind::Keyword)
    );

    let use_node_incremental = doc
        .tree()
        .root_node()
        .descendant_for_byte_range(use_start, use_end)
        .expect("use node after incremental parse");
    assert_eq!(use_node_incremental.kind(), "use");
}

#[test]
fn highlighting_from_the_middle_keeps_spans_sorted_and_apart() {
    let lines = 60usize;
    let mut src = String::new();
    for i in 0..lines {
        src.push_str(&format!(
            "fn item_{i:05}() {{ let value_{i} = {i}; if value_{i} > 0 {{ println!(\"{}\", value_{i}); }} }}\n",
            i
        ));
    }

    let rope = Rope::from_str(&src);
    let doc = SyntaxDocument::for_path(Path::new("large_range.rs"), &rope).expect("rust syntax");
    let start = 20usize;
    let spans = highlight_lines(&doc, &rope, start, 40);
    let whole = highlight_lines(&doc, &rope, 0, lines);
    assert_eq!(spans, whole[start..40]);

    for (line_index, line) in spans.iter().enumerate() {
        assert!(!line.is_empty());
        let line_len = rope.line(start + line_index).len_bytes();
        for span in line {
            assert!(span.start < span.end);
            assert!(span.end <= line_len);
        }
        for pair in line.windows(2) {
            assert!(pair[0].start <= pair[1].start);
            assert!(pair[0].end <= pair[1].start);
        }
    }
}

#[test]
fn test_highlight_json_string_number_keyword() {
    let src = r#"{"name": "nekode", "version": 1, "active": true, "data": null}"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.json"), &rope).expect("json syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);

    let idx_name_key = src.find("\"name\"").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_name_key),
        Some(HighlightKind::String)
    );

    let idx_true = src.find("true").unwrap();
    assert_eq!(kind_at(&spans[0], idx_true), Some(HighlightKind::Keyword));

    let idx_null = src.find("null").unwrap();
    assert_eq!(kind_at(&spans[0], idx_null), Some(HighlightKind::Keyword));
}

#[test]
fn test_highlight_yaml_string_keyword() {
    let src = "name: nekode\nactive: true\ncount: 42\n# comment\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.yaml"), &rope).expect("yaml syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    let comment_line = 3;
    let idx_comment = 0;
    assert_eq!(
        kind_at(&spans[comment_line], idx_comment),
        Some(HighlightKind::Comment)
    );
}

#[test]
fn test_highlight_html_tags_and_attributes() {
    let src = r#"<div class="main"><p>Hello</p></div>"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.html"), &rope).expect("html syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);

    let idx_div = src.find("div").unwrap();
    assert_eq!(kind_at(&spans[0], idx_div), Some(HighlightKind::Tag));

    let idx_class = src.find("class").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_class),
        Some(HighlightKind::TagAttribute)
    );

    let idx_attr_val = src.find("\"main\"").unwrap();
    assert_eq!(
        kind_at(&spans[0], idx_attr_val),
        Some(HighlightKind::String)
    );
}

#[test]
fn test_highlight_html_embedded_css_and_js_raw_text() {
    let src = "<style>\n.main { color: red; }\n</style>\n<script>\nconst answer = greet(42);\n</script>\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.html"), &rope).expect("html syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    let css_line = ".main { color: red; }";
    let idx_selector = css_line.find(".main").unwrap() + 1;
    let idx_property = css_line.find("color").unwrap();
    assert_eq!(kind_at(&spans[1], idx_selector), Some(HighlightKind::Type));
    assert_eq!(
        kind_at(&spans[1], idx_property),
        Some(HighlightKind::Variable)
    );

    let js_line = "const answer = greet(42);";
    let idx_const = js_line.find("const").unwrap();
    let idx_answer = js_line.find("answer").unwrap();
    let idx_greet = js_line.find("greet").unwrap();
    let idx_number = js_line.find("42").unwrap();
    assert_eq!(kind_at(&spans[4], idx_const), Some(HighlightKind::Keyword));
    assert_eq!(
        kind_at(&spans[4], idx_answer),
        Some(HighlightKind::Variable)
    );
    assert_eq!(kind_at(&spans[4], idx_greet), Some(HighlightKind::Function));
    assert_eq!(kind_at(&spans[4], idx_number), Some(HighlightKind::Number));
}

#[test]
fn test_highlight_xml_tags_and_attributes() {
    let src = r#"<root attr="val"><child/></root>"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.xml"), &rope).expect("xml syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    for (token, kind) in [
        ("root", HighlightKind::Tag),
        ("attr", HighlightKind::TagAttribute),
        ("\"val\"", HighlightKind::String),
        ("child", HighlightKind::Tag),
    ] {
        assert_eq!(
            kind_at(&spans[0], src.find(token).unwrap()),
            Some(kind),
            "{token}"
        );
    }
}

#[test]
fn test_highlight_xml_text_content_is_not_keyword() {
    let src = "<root>hello</root>";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.xml"), &rope).expect("xml syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);
    let idx_text = src.find("hello").expect("text content");
    assert_ne!(kind_at(&spans[0], idx_text), Some(HighlightKind::Keyword));

    let snippet_spans = highlight_snippet(LanguageId::Xml, src);
    assert_eq!(snippet_spans.len(), 1);
    assert_ne!(
        kind_at(&snippet_spans[0], idx_text),
        Some(HighlightKind::Keyword)
    );
}

#[test]
fn test_highlight_css_selectors_and_properties() {
    let src = ".main { color: red; font-size: 14px; }\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.css"), &rope).expect("css syntax");

    let spans = highlight_lines(&doc, &rope, 0, 1);

    let idx_class = src.find(".main").unwrap() + 1;
    assert_eq!(kind_at(&spans[0], idx_class), Some(HighlightKind::Type));

    let idx_color = src.find("color").unwrap();
    assert_eq!(kind_at(&spans[0], idx_color), Some(HighlightKind::Variable));
}

#[test]
fn test_highlight_toml_string_and_number() {
    let src = "[package]\nname = \"nekode\"\nversion = 1\nenabled = true\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.toml"), &rope).expect("toml syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    let line1_spans = &spans[1];
    let line = "name = \"nekode\"";
    let idx_str = line.find("\"nekode\"").unwrap();
    assert!(line1_spans
        .iter()
        .any(|s| s.kind == HighlightKind::String && s.start <= idx_str && idx_str < s.end));
}

#[test]
fn test_highlight_sql_comment_string_number_and_keyword() {
    let src =
        "-- list active users\nSELECT name, age FROM users WHERE id = 42 AND status = 'ok';\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.sql"), &rope).expect("sql syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    let idx_comment = 0;
    assert_eq!(
        kind_at(&spans[0], idx_comment),
        Some(HighlightKind::Comment)
    );

    let line = "SELECT name, age FROM users WHERE id = 42 AND status = 'ok';";
    let idx_keyword = line.find("SELECT").unwrap();
    let idx_where = line.find("WHERE").unwrap();
    let idx_number = line.find("42").unwrap();
    let idx_string = line.find("'ok'").unwrap() + 1;
    assert_eq!(
        kind_at(&spans[1], idx_keyword),
        Some(HighlightKind::Keyword)
    );
    assert_eq!(
        kind_at(&spans[1], idx_where),
        Some(HighlightKind::KeywordControl)
    );
    assert_eq!(kind_at(&spans[1], idx_number), Some(HighlightKind::Number));
    assert_eq!(kind_at(&spans[1], idx_string), Some(HighlightKind::String));

    let snippet_spans = highlight_snippet(LanguageId::Sql, "SELECT 1;");
    assert_eq!(snippet_spans.len(), 1);
    assert!(snippet_spans[0]
        .iter()
        .any(|s| s.kind == HighlightKind::Keyword && s.start == 0));
    assert_eq!(kind_at(&snippet_spans[0], 7), Some(HighlightKind::Number));
}

#[test]
fn test_highlight_sql_create_table_ddl_does_not_degrade_on_constraints() {
    let src = "CREATE TABLE IF NOT EXISTS auth_account (\n  id UUID PRIMARY KEY,\n  user_id UUID NOT NULL UNIQUE,\n  login_name VARCHAR(64) NOT NULL UNIQUE,\n  email VARCHAR(128) NOT NULL UNIQUE,\n  password_hash VARCHAR(255) NOT NULL,\n  password_algo VARCHAR(32) NOT NULL,\n  status SMALLINT NOT NULL,\n  failed_login_count INT NOT NULL DEFAULT 0,\n  locked_until TIMESTAMPTZ NULL,\n  last_login_at TIMESTAMPTZ NULL,\n  created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,\n  updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,\n  CONSTRAINT chk_auth_account_status CHECK (status IN (1, 2, 3))\n);\n\nCREATE INDEX IF NOT EXISTS idx_auth_account_status\n  ON auth_account(status);\n\nCREATE TABLE IF NOT EXISTS auth_refresh_token (\n  id UUID PRIMARY KEY,\n  account_id UUID NOT NULL REFERENCES auth_account(id),\n  token_hash VARCHAR(128) NOT NULL UNIQUE,\n  client_id VARCHAR(64) NULL,\n  expires_at TIMESTAMPTZ NOT NULL,\n  revoked_at TIMESTAMPTZ NULL,\n  created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP\n);\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("ddl.sql"), &rope).expect("sql syntax");
    let lines: Vec<&str> = src.lines().collect();
    let spans = highlight_lines(&doc, &rope, 0, lines.len());

    let assert_kind = |line_index: usize, token: &str, expected: HighlightKind| {
        let line = lines[line_index];
        let idx = line.find(token).expect("token exists in line");
        assert!(
            spans[line_index]
                .iter()
                .any(|s| s.kind == expected && s.start <= idx && idx < s.end),
            "expected {:?} at token `{}` in line {}: `{}`; spans: {:?}",
            expected,
            token,
            line_index,
            line,
            spans[line_index]
        );
    };

    let assert_not_keyword = |line_index: usize, token: &str| {
        let line = lines[line_index];
        let idx = line.find(token).expect("token exists in line");
        assert_ne!(
            kind_at(&spans[line_index], idx),
            Some(HighlightKind::Keyword)
        );
    };

    assert_kind(2, "UNIQUE", HighlightKind::Keyword);
    assert_kind(3, "VARCHAR", HighlightKind::Type);
    assert_kind(3, "64", HighlightKind::Number);
    assert_kind(8, "0", HighlightKind::Number);
    assert_kind(9, "TIMESTAMPTZ", HighlightKind::Type);
    assert_kind(11, "TIMESTAMPTZ", HighlightKind::Type);
    assert_kind(16, "IF", HighlightKind::Keyword);

    assert_not_keyword(17, "auth_account");
    assert_not_keyword(19, "auth_refresh_token");
    assert_not_keyword(21, "auth_account");
}

#[test]
fn test_highlight_bash_commands_and_keywords() {
    let src = "#!/bin/bash\nif [ -f file ]; then\n  echo \"hello\"\nfi\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.sh"), &rope).expect("bash syntax");

    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    let line2 = "  echo \"hello\"";
    let idx_str = line2.find("\"hello\"").unwrap();
    assert_eq!(kind_at(&spans[2], idx_str), Some(HighlightKind::String));
}

#[test]
fn test_highlight_go_operators_are_not_classified() {
    let src = r#"package main

func f(a, b, c, d, e, y int) {
    if a == b || a != c && d == e {
        x := y
        x = 1
    }
}
"#;

    let spans = highlight_snippet(LanguageId::Go, src);
    let lines: Vec<&str> = src.lines().collect();

    let assert_no_span_at = |line: usize, needle: &str| {
        let idx = lines[line].find(needle).expect("needle must exist");
        for off in 0..needle.len() {
            let pos = idx + off;
            assert!(
                !spans[line].iter().any(|s| s.start <= pos && pos < s.end),
                "operator `{}` in line {} should not be highlighted; spans: {:?}",
                needle,
                line,
                spans[line]
            );
        }
    };

    // if a == b || a != c && d == e {
    assert_no_span_at(3, "==");
    assert_no_span_at(3, "||");
    assert_no_span_at(3, "!=");
    assert_no_span_at(3, "&&");

    // x := y
    assert_no_span_at(4, ":=");

    // x = 1
    assert_no_span_at(5, "=");
}

#[test]
fn test_go_import_paths_are_strings() {
    let src = r#"package main

import (
	"log/slog"
	"net/http"
	"strings"
)

func main() {}
"#;
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("test.go"), &rope).expect("go syntax");
    let spans = highlight_lines(&doc, &rope, 0, rope.len_lines());

    // Helper: find the byte range of `needle` in `line_str`
    let find_in_line = |line: usize, needle: &str| -> (usize, usize) {
        let line_str = rope.line(line).to_string();
        let start = line_str
            .find(needle)
            .unwrap_or_else(|| panic!("'{}' not found in line {}", needle, line));
        (start, start + needle.len())
    };

    // Line 3: \t"log/slog"
    let (start, end) = find_in_line(3, "\"log/slog\"");
    let line_spans = &spans[3];
    // The entire import path including quotes should be a single String span
    let covering = line_spans.iter().find(|s| s.start <= start && s.end >= end);
    assert!(
        covering.is_some_and(|s| s.kind == HighlightKind::String),
        "\"log/slog\" should be a single String span, got: {:?}",
        line_spans
    );

    // Line 4: \t"net/http"
    let (start, end) = find_in_line(4, "\"net/http\"");
    let covering = spans[4].iter().find(|s| s.start <= start && s.end >= end);
    assert!(
        covering.is_some_and(|s| s.kind == HighlightKind::String),
        "\"net/http\" should be a single String span, got: {:?}",
        spans[4]
    );

    // Line 5: \t"strings"
    let (start, end) = find_in_line(5, "\"strings\"");
    let covering = spans[5].iter().find(|s| s.start <= start && s.end >= end);
    assert!(
        covering.is_some_and(|s| s.kind == HighlightKind::String),
        "\"strings\" should be a single String span, got: {:?}",
        spans[5]
    );

    // Line 2: "import" should be KeywordControl
    let (start, _end) = find_in_line(2, "import");
    let covering = spans[2].iter().find(|s| s.start <= start && start < s.end);
    assert!(
        covering.is_some_and(|s| s.kind == HighlightKind::KeywordControl),
        "import should be KeywordControl, got: {:?}",
        spans[2]
    );
}

/// 随便编辑一通，每步都和从头解析的结果比较。
#[test]
fn incremental_highlights_always_match_a_fresh_parse() {
    let samples = [
        ("a.rs", "fn a() {\n    let s = \"x\"; // é中\n}\n/* b */ fn b() {}\n"),
        ("a.html", "<p>x</p>\n<style>\na { color: red; }\n</style>\n<script>\nlet x = 1;\n</script>\n<script>\nlet y = `z`;\n</script>\n"),
        ("a.py", "def f(x):\n    \"\"\"doc\"\"\"\n    return f\"{x}\"\n"),
    ];
    let pieces = [
        "\"",
        "// é\n",
        "/*",
        "*/",
        "x",
        "\n",
        "中 = 1;\n",
        "<script>",
        "</script>",
        "",
    ];
    let mut seed = 7u32;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % limit.max(1)
    };
    for (name, text) in samples {
        let mut rope = Rope::from_str(text);
        let mut doc = SyntaxDocument::for_path(Path::new(name), &rope).unwrap();
        for step in 0..120 {
            // 每处改动的位置以前面几处已经改完为准。
            let mut changes = Vec::new();
            for _ in 0..=random(3) {
                let start = random(rope.len_chars() + 1);
                let end = (start + random(4)).min(rope.len_chars());
                let change = TextChange {
                    start,
                    deleted: rope.slice(start..end).to_string().into(),
                    inserted: pieces[random(pieces.len())].into(),
                };
                change.apply(&mut rope);
                changes.push(change);
            }
            doc.apply_changes(&rope, &changes);
            let fresh = SyntaxDocument::for_path(Path::new(name), &rope).unwrap();
            let lines = rope.len_lines();
            assert_eq!(
                highlight_lines(&doc, &rope, 0, lines),
                highlight_lines(&fresh, &rope, 0, lines),
                "{name} step {step}:\n{rope}"
            );
        }
    }
}

#[test]
fn large_files_are_parsed_in_the_background_and_catch_up_with_edits() {
    let line = "fn name() { let value = 1; }\n";
    let mut rope = Rope::from_str(&line.repeat(BACKGROUND_PARSE_BYTES / line.len() + 10));
    let mut doc = SyntaxDocument::for_path(Path::new("a.rs"), &rope).unwrap();
    let kind_at_start = |doc: &SyntaxDocument, rope: &Rope| {
        let spans = highlight_lines(doc, rope, 0, 1);
        spans[0].first().map(|span| (span.kind, span.start))
    };
    assert_eq!(kind_at_start(&doc, &rope), None);

    let job = doc.next_parse_job(&rope).expect("a new file needs parsing");
    assert!(doc.next_parse_job(&rope).is_none(), "one job at a time");

    // 解析期间又输入了内容：结果回来后先挪好位置，再解析一次。
    insert(&mut doc, &mut rope, 0, "  ");
    let revision = doc.revision();
    assert!(doc.accept(job.clone().run().unwrap()));
    assert!(doc.revision() > revision);
    assert_eq!(
        kind_at_start(&doc, &rope),
        Some((HighlightKind::Keyword, 2))
    );
    assert!(!doc.accept(job.run().unwrap()), "already taken");

    insert(&mut doc, &mut rope, 0, "//");
    let job = doc.next_parse_job(&rope).expect("edits made it stale");
    assert!(doc.accept(job.run().unwrap()));
    assert_eq!(
        kind_at_start(&doc, &rope),
        Some((HighlightKind::Comment, 0))
    );
    assert!(doc.next_parse_job(&rope).is_none());
}

#[test]
fn a_file_that_parses_slowly_goes_to_the_background_until_it_is_fast_again() {
    let mut rope = Rope::from_str(&"fn name() { let value = 1; }\n".repeat(500));
    let parse = |budget| SyntaxTrees::parse(LanguageId::Rust, &rope, None, budget);
    assert!(parse(Some(Duration::from_micros(1))).is_none());
    assert!(parse(None).is_some());

    let mut doc = SyntaxDocument::for_path(Path::new("a.rs"), &rope).unwrap();
    insert(&mut doc, &mut rope, 0, " ");
    assert!(doc.next_parse_job(&rope).is_none(), "parsed in place");
    doc.is_slow = true;
    insert(&mut doc, &mut rope, 0, " ");
    let job = doc.next_parse_job(&rope).expect("left to the background");
    assert!(doc.accept(job.run().unwrap()));
    insert(&mut doc, &mut rope, 0, " ");
    assert!(doc.next_parse_job(&rope).is_none(), "in place again");
}

/// 第一个 `fn` 前面多了个字母，语法出错，纠错之后几乎每行深一层。
#[test]
fn a_tree_a_thousand_levels_deep_is_still_fast() {
    let functions = (0..2000).map(|i| format!("fn f{i}(x: u32) -> u32 {{ x + {i} }} // (\n"));
    let text = Rope::from_str(&format!("a{}", functions.collect::<String>()));
    let doc = SyntaxDocument::for_path(Path::new("deep.rs"), &text).unwrap();
    let mut depth = 0;
    visit_nodes(&doc.trees().main, 0..text.len_bytes(), |node| {
        depth = depth.max(node.depth());
        true
    });
    assert!(depth > 500, "{depth}");

    let started = Instant::now();
    let middle = text.line_to_byte(1000);
    let mut literals = LiteralScan::new(Some(&doc));
    for byte in (middle - 500..middle + 500).rev() {
        let line = text.byte_to_line(byte);
        let comment = text.line_to_byte(line) + text.line(line).to_string().find("//").unwrap();
        let is_comment = byte >= comment && text.byte(byte) != b'\n';
        assert_eq!(doc.is_in_string_or_comment(byte), is_comment, "{byte}");
        assert_eq!(literals.contains(byte), is_comment, "{byte}");
    }
    highlight_lines(&doc, &text, 1000, 1050);
    // 只防平方级的写法，例如沿 `Node::parent` 一层层往上找。
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

#[test]
fn code_inside_a_rust_macro_is_coloured_like_any_other_code() {
    let kinds = |text: &str| -> Vec<(String, HighlightKind)> {
        let spans = highlight_snippet(LanguageId::Rust, text);
        let spans = spans[0].iter();
        spans
            .map(|span| (text[span.start..span.end].to_string(), span.kind))
            .collect()
    };
    let code = "a.len(), b.c, f(x), 0..y, Some(3)";
    let in_function = kinds(&format!("fn f() {{ g({code}) }}"));
    let in_macro = kinds(&format!("fn f() {{ g!({code}) }}"));
    // 除了开头的 `g` 和 `g!`，其余每一段都一样。
    let at = in_function
        .iter()
        .position(|(text, _)| text == "g")
        .unwrap();
    assert_eq!(in_macro[at], ("g!".to_string(), HighlightKind::Macro));
    assert_eq!(in_macro[at + 1..], in_function[at + 1..]);

    let nested = kinds("std::write!(out, format!(\"{}\", a != b));");
    assert_eq!(nested[0], ("std::write!".to_string(), HighlightKind::Macro));
    assert_eq!(nested[1], ("format!".to_string(), HighlightKind::Macro));
    assert!(nested.iter().all(|(text, _)| text != "a"), "{nested:?}");
    let negated = kinds("assert!(!(a));");
    assert_eq!(negated, [("assert!".to_string(), HighlightKind::Macro)]);
}

/// 每个节点的种类、位置和层级，从上到下。
fn all_nodes(tree: &Tree) -> Vec<(&str, Range<usize>, usize)> {
    let mut nodes = Vec::new();
    let mut cursor = tree.walk();
    let mut depth = 0;
    loop {
        let node = cursor.node();
        nodes.push((node.kind(), node.byte_range(), depth));
        if cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return nodes;
            }
            depth -= 1;
        }
    }
}

#[test]
fn identical_code_shares_its_nodes_but_keeps_its_own_places() {
    let src = "fn a() {\n    f(x, g(x), g(x));\n}\nfn a() {\n    f(x, g(x), g(x));\n}\nfn a() {\n    f(x, g(x), g(x));\n}\n";
    let rope = Rope::from_str(src);
    let doc = SyntaxDocument::for_path(Path::new("same.rs"), &rope).expect("rust syntax");
    let root = doc.tree().root_node();
    // 第一个函数前面没有换行，和后两个不一样。
    let name = |function| root.child(function).and_then(|function| function.child(1));
    let (second, third) = (name(1).unwrap(), name(2).unwrap());
    assert_eq!(second.id(), third.id());
    assert_ne!(second, third);
    assert_eq!(
        (second.start_position().row, third.start_position().row),
        (3, 6)
    );

    // `x` 有好几份，每一份都要找到自己的上一级，不能找到别处去。
    let kinds_above = |byte: usize| {
        let mut kinds = Vec::new();
        let mut node = root.descendant_for_byte_range(byte, byte + 1);
        while let Some(current) = node {
            assert!(current.byte_range().contains(&byte));
            kinds.push(current.kind());
            node = current.parent();
        }
        kinds
    };
    let calls = |byte: usize| {
        let kinds = kinds_above(byte);
        kinds
            .iter()
            .filter(|kind| **kind == "call_expression")
            .count()
    };
    let depths: Vec<_> = src
        .match_indices('x')
        .map(|(byte, _)| calls(byte))
        .collect();
    assert_eq!(depths, [1, 2, 2, 1, 2, 2, 1, 2, 2]);
}

#[test]
fn editing_shared_nodes_changes_only_the_edited_place() {
    let item = "    {\"name\": \"a\", \"tags\": [1, 2, 3]},\n";
    let mut rope = Rope::from_str(&format!("[\n{}    0\n]\n", item.repeat(200)));
    let path = Path::new("same.json");
    let mut doc = SyntaxDocument::for_path(path, &rope).expect("json syntax");
    let before = doc.tree().clone();
    let nodes_before = all_nodes(&before);

    // 有的改完还合法，有的不合法。
    for (line, text) in [(100, "7"), (3, "{"), (150, "\n"), (60, "\"")] {
        let start = rope.line_to_char(line) + 10;
        insert(&mut doc, &mut rope, start, text);
        let fresh = SyntaxDocument::for_path(path, &rope).expect("json syntax");
        assert_eq!(
            doc.tree().root_node().has_error(),
            fresh.tree().root_node().has_error()
        );
    }
    // 手上的旧树和新树共用节点，不能跟着变。
    assert_eq!(all_nodes(&before), nodes_before);

    let mut rope = Rope::from_str(&format!("[\n{}    0\n]\n", item.repeat(200)));
    let mut doc = SyntaxDocument::for_path(path, &rope).expect("json syntax");
    let start = rope.line_to_char(100) + 13;
    insert(&mut doc, &mut rope, start, "more");
    let fresh = SyntaxDocument::for_path(path, &rope).expect("json syntax");
    assert_eq!(all_nodes(doc.tree()), all_nodes(fresh.tree()));
}

/// 每段文字是什么颜色，按它在代码里第一次出现的位置算。
fn assert_kinds(path: &str, code: &str, expected: &[(&str, HighlightKind)]) {
    let rope = Rope::from_str(code);
    let doc = SyntaxDocument::for_path(Path::new(path), &rope).expect(path);
    let lines = highlight_lines(&doc, &rope, 0, rope.len_lines());
    for (text, kind) in expected {
        let at = code.find(text).expect(text);
        let line = rope.byte_to_line(at);
        let found = kind_at(&lines[line], at - rope.line_to_byte(line));
        assert_eq!(found, Some(*kind), "{path}: {text}");
    }
}

#[test]
fn cuda_code_is_understood() {
    use HighlightKind::*;
    let code = r#"#pragma once
__constant__ int kN = 4;
struct __align__(16) Tile { __device__ int sum() const { return 0; } int data; };
DEV u32 add(u32 b) { asm volatile("add %0;" : R64("=r", b, 0) :: "memory"); return b; }
template <int N> __global__ __launch_bounds__(128) void run(float* a) {
  #pragma unroll
  for (int i = 0; i < N; ++i) if (unsigned(i) < 3) a[i] = scale(a[i]);
}
void host() { run<4><<<grid, block>>>(p); }
"#;
    let expected = [
        ("#pragma once", Macro),
        ("__constant__", Keyword),
        ("__align__", Keyword),
        ("16", Number),
        ("Tile", Type),
        ("sum", Function),
        ("data", Property),
        ("DEV", Macro),
        ("add(", Function),
        ("R64", Macro),
        ("\"=r\"", String),
        ("\"memory\"", String),
        ("return b", KeywordControl),
        ("__global__", Keyword),
        ("run(", Function),
        ("unroll", Macro),
        ("for", KeywordControl),
        ("unsigned", Keyword),
        ("scale", Function),
        ("run<4>", Function),
    ];
    assert_kinds("a.cu", code, &expected);
    let rope = Rope::from_str(code);
    let doc = SyntaxDocument::for_path(Path::new("a.cu"), &rope).unwrap();
    assert!(!doc.tree().root_node().has_error());
}

#[test]
fn editing_around_skipped_code_matches_a_fresh_parse() {
    let mut rope =
        Rope::from_str("void f() {\n  for (;;) { g(1); }\n}\nint h(int x) { return x; }\n");
    let mut doc = SyntaxDocument::for_path(Path::new("a.cu"), &rope).unwrap();
    let edits = [
        (13, "#pragma unroll\n  "),
        (0, "DEV "),
        (4, "static "),
        (38, "if (unsigned(a) < 2) "),
        (0, "// 中文\n#pragma once\n"),
    ];
    for (start, text) in edits {
        insert(&mut doc, &mut rope, start, text);
        let fresh = SyntaxDocument::for_path(Path::new("a.cu"), &rope).unwrap();
        assert_eq!(all_nodes(doc.tree()), all_nodes(fresh.tree()), "{rope}");
        let lines = rope.len_lines();
        assert_eq!(
            highlight_lines(&doc, &rope, 0, lines),
            highlight_lines(&fresh, &rope, 0, lines)
        );
    }
}

#[test]
fn a_header_guard_does_not_colour_the_code_inside_it() {
    use HighlightKind::*;
    let code = "#ifndef A_H\n#define A_H\nint value = other;\n#endif\n";
    assert_kinds(
        "a.h",
        code,
        &[("#ifndef", Macro), ("A_H", Macro), ("#endif", Macro)],
    );
    let rope = Rope::from_str(code);
    let doc = SyntaxDocument::for_path(Path::new("a.h"), &rope).unwrap();
    let lines = highlight_lines(&doc, &rope, 2, 3);
    assert_eq!(kind_at(&lines[0], "int value = ".len()), None);
}

#[test]
fn build_files_and_lua_are_highlighted() {
    use HighlightKind::*;
    let cmake =
        "# hi\nproject(app CUDA)\nif(NOT USE_FP16)\n  set(SRC \"a ${B}\" ${C} 3.20)\nendif()\n";
    let expected = [
        ("# hi", Comment),
        ("project", Function),
        ("CUDA", Constant),
        ("if", KeywordControl),
        ("NOT", KeywordOperator),
        ("USE_FP16", Constant),
        ("\"a ", String),
        ("${C}", Variable),
        ("3.20", Number),
    ];
    assert_kinds("CMakeLists.txt", cmake, &expected);

    let make = "# hi\nCC := nvcc\ninclude x.mk\nall: $(OBJ)\n\t@$(CC) -c\nifeq ($(D),1)\nendif\n";
    let expected = [
        ("# hi", Comment),
        ("CC", Variable),
        ("include", Keyword),
        ("all", Function),
        ("$(OBJ)", Variable),
        ("ifeq", KeywordControl),
    ];
    assert_kinds("Makefile", make, &expected);

    let docker = "# hi\nFROM python:3.11 AS base\nENV KEY=1\nRUN if true; then ls \"$x\"; fi\nRUN pip install torch\nCOPY --from=base /a /b\n";
    let expected = [
        ("# hi", Comment),
        ("FROM", Keyword),
        ("python", Type),
        ("KEY", Variable),
        ("RUN", Keyword),
        ("if", Keyword),
        ("\"$x\"", String),
        ("pip", Function),
        ("--from", Attribute),
    ];
    assert_kinds("Dockerfile", docker, &expected);

    let lua = "-- hi\nlocal M = {}\nfunction M.setup(opts)\n  if opts.on then vim.run(nil, 1) end\n  self:go(\"x\")\nend\n";
    let expected = [
        ("-- hi", Comment),
        ("local", Keyword),
        ("M", Variable),
        ("setup", Function),
        ("opts", Parameter),
        ("if", KeywordControl),
        ("on then", Property),
        ("run", Method),
        ("nil", Keyword),
        ("1", Number),
        ("go", Method),
        ("\"x\"", String),
    ];
    assert_kinds("a.lua", lua, &expected);
}

#[test]
fn sql_comment_statements_are_not_comments() {
    use HighlightKind::*;
    let code = "COMMENT ON TABLE t IS 'hi';\nSELECT 1 WHERE a = 'b';\n";
    let expected = [
        ("COMMENT", Keyword),
        ("'hi'", String),
        ("SELECT", Keyword),
        ("1", Number),
        ("WHERE", KeywordControl),
    ];
    assert_kinds("a.sql", code, &expected);
    let rope = Rope::from_str(code);
    let doc = SyntaxDocument::for_path(Path::new("a.sql"), &rope).unwrap();
    assert!(!doc.is_in_string_or_comment(1));
    assert!(doc.is_in_string_or_comment(code.find("hi").unwrap()));
}

#[test]
fn code_inside_a_string_is_not_text() {
    // `^` 下面的是代码，其余都是字符串；最后的空格和分号不看。
    let cases = [
        ("a.ts", "`a ${user.na} b`", "     ^^^^^^^   "),
        ("a.ts", "`${f(`${x}`)}${y}`", "   ^^   ^  ^   ^  "),
        // 还没写完时连引号都不成字符串，要紧的是里面的算代码。
        ("a.js", "`a ${user.", "^  ^^^^^^^"),
        ("a.py", "f\"{foo(x)}\"", "   ^^^^^^  "),
        ("a.py", "f\"{a}{b['k']}\"", "   ^  ^^   ^  "),
        ("a.py", "'plain {x}'", "           "),
    ];
    for (path, text, code) in cases {
        let rope = Rope::from_str(text);
        let doc = SyntaxDocument::for_path(Path::new(path), &rope).unwrap();
        let mut scan = LiteralScan::new(Some(&doc));
        let found = (0..text.len()).map(|byte| {
            assert_eq!(doc.is_in_string_or_comment(byte), scan.contains(byte));
            if scan.contains(byte) {
                ' '
            } else {
                '^'
            }
        });
        let found: String = found.collect();
        assert_eq!(found.trim_end(), code.trim_end(), "{text}");
    }
}
