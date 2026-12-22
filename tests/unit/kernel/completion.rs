use super::*;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::services::ports::{EditorConfig, LspInsertTextFormat};

/// 打开 `path`，`|` 是光标。
fn tab(path: &str, content: &str) -> EditorTabState {
    let col = content.find('|').expect("content marks the cursor");
    let col = content[..col].chars().count();
    let config = EditorConfig::default();
    let content = content.replace('|', "");
    let mut tab = EditorTabState::from_file(TabId::new(1), path.into(), &content, &config);
    tab.buffer.set_cursor(0, col);
    tab
}

fn check<T>(path: &str, content: &str, f: impl Fn(&dyn CompletionRules, &CodeContext) -> T) -> T {
    let tab = tab(path, content);
    f(rules_for(tab.language()), &CodeContext::at_cursor(&tab))
}

const FUNCTION: u32 = 3;

fn insertion(path: &str, content: &str, item: LspCompletionItem) -> Snippet {
    check(path, content, |rules, at| rules.insertion(&item, at))
}

fn function(name: &str) -> LspCompletionItem {
    LspCompletionItem {
        label: name.to_string(),
        insert_text: name.to_string(),
        kind: Some(FUNCTION),
        ..Default::default()
    }
}

#[test]
fn code_context_finds_the_name_and_what_it_belongs_to() {
    let cases = [
        ("a.rs", "foo::ba|r", Some(5..8), Some(MemberAccess::Scope)),
        ("a.rs", "foo.|", None, Some(MemberAccess::Dot)),
        ("a.rs", "foo |", None, None),
        ("a.rs", "a: |", None, None),
        ("a.rs", "a 12|", None, None),
        ("a.rs", "名字|", Some(0..2), None),
        ("a.cpp", "p->x|", Some(3..4), Some(MemberAccess::Arrow)),
        // Rust 的 `->` 后面是返回类型。
        ("a.rs", "->x|", Some(2..3), None),
    ];
    for (path, content, word, access) in cases {
        let tab = tab(path, content);
        let at = CodeContext::at_cursor(&tab);
        assert_eq!((at.word, at.member_access), (word, access), "{content}");
    }
}

#[test]
fn completion_is_offered_on_names_but_not_in_text() {
    let cases = [
        ("a.rs", "let x = fo|", true),
        ("a.rs", "foo.|", true),
        ("a.rs", "let x = |", false),
        ("a.rs", "let x = \"fo|\"", false),
        ("a.rs", "/* fo| */", false),
        ("a.rs", "// fo|", false),
        ("a.md", "hel|lo", true),
        ("a.cpp", "p->|", true),
        ("a.cpp", "#|", true),
        ("a.cpp", "#incl|", true),
        ("a.cpp", "#include |", true),
        ("a.cpp", "#include <vec|", true),
        ("a.cpp", "#include \"dir/|", true),
        ("a.cpp", "#include <vector>|", false),
        ("a.cpp", "#include <vector> // no|", false),
    ];
    for (path, content, expected) in cases {
        let actual = check(path, content, |rules, at| rules.completes_at(at));
        assert_eq!(actual, expected, "{path}: {content}");
    }
}

#[test]
fn a_character_that_starts_a_member_asks_right_away() {
    // 光标前的字符刚打完。
    let cases = [
        ("a.rs", "foo.|", true),
        ("a.rs", "foo:|", false),
        ("a.rs", "foo::|", true),
        ("a.rs", "foo->|", false),
        ("a.cpp", "p->|", true),
        ("a.cpp", "a >|", false),
        ("a.cpp", "#|", true),
        ("a.cpp", "a #|", false),
        ("a.cpp", "#include <|", true),
        ("a.cpp", "a <|", false),
        ("a.cpp", "#include <sys/|", true),
        ("a.cpp", "a /|", false),
    ];
    for (path, content, expected) in cases {
        let ch = content.chars().rev().nth(1).unwrap();
        let actual = check(path, content, |rules, at| {
            rules.is_triggered_by(ch, at, &[])
        });
        assert_eq!(actual, expected, "{path}: {content}");
    }
    let asked = |triggers| {
        check("a.rs", "foo(|", |rules, at| {
            rules.is_triggered_by('(', at, triggers)
        })
    };
    assert!(asked(&['(']), "listed by the server");
    assert!(!asked(&['.']));
}

#[test]
fn the_popup_closes_on_characters_that_end_the_name() {
    let cases = [
        ("a.rs", "lhs|", 'x', false),
        ("a.rs", "lhs|", '/', true),
        ("a.rs", "lhs|", ' ', true),
        ("a.py", "lhs|", '/', true),
        ("a.cpp", "lhs|", '/', true),
        ("a.cpp", "p-|", '>', false),
        ("a.cpp", "a|", '>', true),
        ("a.cpp", "#include|", ' ', false),
        ("a.cpp", "#define LEFT|", ' ', true),
        ("a.cpp", "#include <sys|", '/', false),
    ];
    for (path, content, ch, expected) in cases {
        let actual = check(path, content, |rules, at| rules.closes_on(ch, at));
        assert_eq!(actual, expected, "{path}: {content} + {ch}");
    }
}

#[test]
fn the_prefix_of_a_header_is_its_whole_path() {
    assert_eq!(check("a.rs", "a.fo|o", |rules, at| rules.prefix(at)), 2..4);
    let header = check("a.cpp", "#include <sys/ty|", |rules, at| rules.prefix(at));
    assert_eq!(header, 10..16);
}

#[test]
fn only_c_family_functions_get_call_parentheses() {
    let cases = [
        ("a.rs", "pr|", "print", "print"),
        ("A.java", "pr|", "print", "print"),
        ("a.cpp", "pr|", "printf", "printf()"),
        // 已经有括号了，不再加一对。
        ("a.cpp", "pr|(1)", "printf", "printf"),
        ("a.cpp", "pr|i(1)", "printf", "printf"),
        ("a.cpp", "obj->|", "push_back", "push_back"),
        ("a.cpp", "std::|", "move", "move"),
        ("a.cpp", "#include <vec|", "vector", "vector"),
        ("a.cpp", "op|", "operator()", "operator()"),
    ];
    for (path, content, name, expected) in cases {
        let inserted = insertion(path, content, function(name));
        assert_eq!(inserted.text, expected, "{path}: {content}");
    }

    let inserted = insertion("a.cpp", "pr|", function("printf"));
    assert_eq!(inserted, Snippet::parse("printf($0)"));
    let keyword = LspCompletionItem {
        kind: Some(14),
        ..function("int")
    };
    assert_eq!(insertion("a.cpp", "in|", keyword).text, "int");
}

#[test]
fn rust_functions_get_a_return_type() {
    let item = LspCompletionItem {
        label: "fn".to_string(),
        insert_text: "fn $1($2) {\n    $0\n}".to_string(),
        insert_text_format: LspInsertTextFormat::Snippet,
        ..Default::default()
    };
    let inserted = insertion("a.rs", "fn|", item);
    assert_eq!(inserted.text, "fn name(args) -> Ret {\n    \n}");
    let order: Vec<u32> = inserted.tabstops.iter().map(|stop| stop.index).collect();
    assert_eq!(order, [1, 2, 3, 0]);
}

#[test]
fn directives_and_headers_are_offered_without_a_server() {
    let offered = |path, content| {
        check(path, content, |rules, at| {
            let items = rules.fallback_items(at);
            let texts = items.into_iter().map(|item| item.insert_text);
            texts.collect::<Vec<_>>()
        })
    };
    let directives = offered("a.cpp", "#|");
    assert_eq!(directives[..2], ["include ", "define "]);
    assert!(directives.contains(&"endif".to_string()));
    assert_eq!(offered("a.cpp", "#include |"), ["<$0>", "\"$0\""]);
    assert!(offered("a.cpp", "x|").is_empty());
    assert!(offered("a.rs", "#|").is_empty());
}
