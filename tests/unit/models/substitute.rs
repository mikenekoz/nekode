use super::*;

/// 整篇文字换完的样子。
fn replaced(text: &str, pattern: &str, template: &str, every_match: bool) -> String {
    let rope = Rope::from_str(text);
    let regex = compile_vim(pattern, false).unwrap();
    let edits = Substitution::new(regex, template, every_match);
    let rows = 0..=rope.len_lines() - 1;
    let mut after = rope.clone();
    for (range, new) in edits.replacements(&rope, rows).into_iter().rev() {
        after.remove(range.clone());
        after.insert(range.start, &new);
    }
    after.to_string()
}

#[test]
fn replaces_the_first_or_every_match_in_a_line() {
    assert_eq!(replaced("a a\na a\n", "a", "b", false), "b a\nb a\n");
    assert_eq!(replaced("a a\na a\n", "a", "b", true), "b b\nb b\n");
}

#[test]
fn the_template_can_reuse_what_was_found() {
    assert_eq!(replaced("ab", r"\(a\)\(b\)", r"\2\1", false), "ba");
    assert_eq!(replaced("ab", "ab", r"[&] \& \0", false), "[ab] & ab");
    assert_eq!(replaced("foo bar", r"\w\+", r"\u&", true), "Foo Bar");
    for template in [r"\u\L&", r"\L\u&"] {
        assert_eq!(
            replaced("HELLO wORLD", r"\w\+", template, true),
            "Hello World"
        );
    }
    assert_eq!(replaced("hello", r"\w\+", r"\l\U&", true), "hELLO");
    assert_eq!(replaced("foo", r"\w\+", r"\u\E&", true), "foo");
    assert_eq!(
        replaced("foo bar", r"\(foo\) \(bar\)", r"\U\1\E-\2", false),
        "FOO-bar"
    );
    assert_eq!(replaced("a,b", ",", r"\r", false), "a\nb");
    assert_eq!(replaced("a,b", ",", r"\t", false), "a\tb");
}

#[test]
fn vim_patterns_mean_what_they_mean_in_vim() {
    for (text, pattern, expected) in [
        ("a+b aab", "a+b", "X aab"),
        ("a+b aab", r"a\+b", "a+b X"),
        ("a+b aab", r"\va+b", "a+b X"),
        ("f(x)", "f(x)", "X"),
        ("cat concat", r"\<cat\>", "X concat"),
        ("aaa", r"a\{2}", "Xa"),
        ("<a><b>", r"<.\{-}>", "X<b>"),
        ("one two", r"one\|two", "X two"),
        ("a.b", r"\V.", "aXb"),
        ("x1y", r"[0-9]", "xXy"),
        ("x1y", r"\d", "xXy"),
        ("Foo", r"\cfoo", "X"),
        ("  a", r"^\s*", "Xa"),
        ("a  ", r"\s\+$", "aX"),
        ("a{b}", "{b}", "aX"),
    ] {
        assert_eq!(replaced(text, pattern, "X", false), expected, "{pattern}");
    }
}

#[test]
fn a_match_may_span_lines() {
    assert_eq!(replaced("a\nb\n", r"a\nb", "ab", false), "ab\n");
}

#[test]
fn what_cannot_be_done_is_said() {
    for pattern in [r"foo\zsbar", r"\(a\)\1", r"a\@!"] {
        let error = compile_vim(pattern, false).unwrap_err();
        assert!(error.contains("not supported"), "{pattern}: {error}");
    }
    assert!(compile_vim(r"\(a", false).is_err());
}
