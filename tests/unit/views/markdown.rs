use super::popup::lay_out;
use super::*;
use crate::ui::core::style::Style;
use crate::ui::core::theme::Theme;
use DocSpanKind::*;

/// 原文、显示出来的文字、有样式的各段。
type Case = (
    &'static str,
    &'static str,
    &'static [(&'static str, DocSpanKind)],
);

fn render(source: &str, row: usize) -> DocLine {
    let rope = Rope::from_str(source);
    MarkdownDocument::new(&rope, 0, None).render_line(row, &rope, 12)
}

/// 每一段有样式的文字。
fn styled(line: &DocLine) -> Vec<(&str, DocSpanKind)> {
    let spans = line.spans.iter();
    let spans = spans.map(|span| (&line.text[span.range.clone()], span.kind));
    spans.collect()
}

#[test]
fn lines_look_like_what_they_mean() {
    let cases: &[Case] = &[
        ("# Title", "Title", &[("Title", Heading(1))]),
        ("  ###### Deep", "Deep", &[("Deep", Heading(6))]),
        ("####### Seven", "####### Seven", &[]),
        ("#tag", "#tag", &[]),
        ("- one", "• one", &[("• ", Marker)]),
        ("  * [x] two", "  • [x] two", &[("• ", Marker)]),
        ("12. three", "12. three", &[("12. ", Marker)]),
        (". three", ". three", &[]),
        ("> said", "│ said", &[("said", Quote), ("│ ", QuoteBar)]),
        ("---", "────────────", &[("────────────", Rule)]),
        ("* * *", "────────────", &[("────────────", Rule)]),
        ("--", "--", &[]),
        ("   ", "", &[]),
    ];
    for (source, text, spans) in cases {
        let line = render(source, 0);
        assert_eq!(line.text, *text, "{source:?}");
        assert_eq!(styled(&line), *spans, "{source:?}");
    }
}

#[test]
fn inline_marks_are_hidden() {
    let cases: &[Case] = &[
        ("a **b** c", "a b c", &[("b", Bold)]),
        ("*中文* _x_", "中文 x", &[("x", Italic), ("中文", Italic)]),
        ("~~old~~", "old", &[("old", Strike)]),
        ("***both***", "both", &[("both", Bold), ("both", Italic)]),
        ("**a `b*` c**", "a b* c", &[("a b* c", Bold), ("b*", Code)]),
        ("*a **b***", "a b", &[("a b", Italic), ("b", Bold)]),
        ("``x ` y``", "x ` y", &[("x ` y", Code)]),
        ("[**go**](a(b)c)!", "go!", &[("go", Link), ("go", Bold)]),
        (r"\*not\* a\b", r"*not* a\b", &[]),
        // 这些不是格式。
        ("2 * 3 * 4", "2 * 3 * 4", &[]),
        ("snake_case_name", "snake_case_name", &[]),
        ("**open", "**open", &[]),
        ("[x] (y) [](z)", "[x] (y) [](z)", &[]),
        ("~5 or ~6", "~5 or ~6", &[]),
        ("`open", "`open", &[]),
    ];
    for (source, text, spans) in cases {
        let line = render(source, 0);
        assert_eq!(line.text, *text, "{source:?}");
        assert_eq!(styled(&line), *spans, "{source:?}");
    }
}

#[test]
fn every_shown_byte_knows_where_it_came_from() {
    // 每个显示出来的字符、以及行尾，对应原文第几个字节。
    let origins = |source: &str| {
        let line = render(source, 0);
        let bytes = line
            .text
            .char_indices()
            .map(|(byte, _)| line.source_byte(byte));
        let all: Vec<usize> = bytes.chain([line.source_byte(line.text.len())]).collect();
        all
    };
    assert_eq!(origins("## ab"), [3, 4, 5]);
    assert_eq!(origins("a **b** c"), [0, 1, 4, 7, 8, 9]);
    assert_eq!(origins(" - ab"), [0, 1, 1, 3, 4, 5]);
    assert_eq!(origins("> a"), [0, 0, 2, 3]);
    assert_eq!(origins("`a`"), [1, 3]);
    assert_eq!(origins(r"\*a"), [1, 2, 3]);
}

#[test]
fn a_fence_ends_at_a_matching_one() {
    let text = "~~~rust ignore\nlet a = 1;\n```\n# b\n~~~~\n# c\n```\nlast";
    let rope = Rope::from_str(text);
    let doc = MarkdownDocument::new(&rope, 0, None);
    let lines: Vec<String> = (0..rope.len_lines())
        .map(|row| doc.render_line(row, &rope, 16).text)
        .collect();
    let expected = [
        "─ code: rust ───",
        "let a = 1;",
        "```",
        "# b",
        "────────────────",
        "c",
        "─ code ─────────",
        // 没有结尾的一直到文件末尾。
        "last",
    ];
    assert_eq!(lines, expected);
    // 同一行里开头又结尾的是行内代码。
    assert_eq!(render("```a``` b", 0).text, "a b");
}

#[test]
fn code_is_highlighted_in_its_own_language() {
    let text = "```rust\nfn a() {}\n// b\n```\n```\nfn a() {}\n```\n";
    let keyword = Syntax(HighlightKind::Keyword);
    assert!(styled(&render(text, 1)).contains(&("fn", keyword)));
    let comment = Syntax(HighlightKind::Comment);
    assert_eq!(styled(&render(text, 2)), [("// b", comment)]);
    // 没写语言的照原样显示。
    assert_eq!(styled(&render(text, 5)), []);

    // 光标所在的行显示原文，颜色不变。
    let rope = Rope::from_str(text);
    let spans = MarkdownDocument::new(&rope, 0, None).source_highlights(2, &rope);
    let spans: Vec<_> = spans.iter().map(|s| (s.start, s.end, s.kind)).collect();
    assert_eq!(spans, [(0, 4, HighlightKind::Comment)]);
}

#[test]
fn code_is_parsed_again_only_when_it_changes() {
    let parsed = |doc: &MarkdownDocument| {
        let code = doc.code.iter().map(|block| block.parsed.get().is_some());
        code.collect::<Vec<bool>>()
    };
    let before = Rope::from_str("```rust\nfn a() {}\n```\n```rust\nfn b() {}\n```\n");
    let old = MarkdownDocument::new(&before, 0, None);
    assert_eq!(parsed(&old), [false, false]);
    old.render_line(1, &before, 0);
    old.render_line(4, &before, 0);

    // 前面加了一块，第一块没变，第二块改了。
    let after = Rope::from_str("```\n```\n\n```rust\nfn a() {}\n```\n```rust\nfn bb() {}\n```\n");
    let mut new = MarkdownDocument::new(&after, 1, None);
    new.reuse(old, &after);
    assert_eq!(parsed(&new), [false, true, false]);
    let keyword = Syntax(HighlightKind::Keyword);
    assert!(styled(&new.render_line(4, &after, 0)).contains(&("fn", keyword)));
}

#[test]
fn the_cursor_row_dims_its_marks() {
    let dimmed = |source: &str| {
        let rope = Rope::from_str(source);
        let spans = MarkdownDocument::new(&rope, 0, None).source_highlights(0, &rope);
        let spans = spans
            .iter()
            .map(|span| source[span.start..span.end].to_string());
        spans.collect::<String>()
    };
    assert_eq!(dimmed("  ## a"), "## ");
    assert_eq!(dimmed("- a"), "- ");
    assert_eq!(dimmed("- [ ] a"), "- [ ]");
    assert_eq!(dimmed("1. a"), "1. ");
    assert_eq!(dimmed("> a"), "> ");
    assert_eq!(dimmed("---"), "---");
    assert_eq!(dimmed("```rust"), "```rust");
    assert_eq!(dimmed("a **b**"), "");
}

#[test]
fn a_tab_in_a_table_cell_takes_one_column() {
    let rope = Rope::from_str("| a\tb | c |\n| --- | --- |\n| wxyz | d |");
    let doc = MarkdownDocument::new(&rope, 0, None);
    let row = |row| doc.render_line(row, &rope, 80).text;
    assert_eq!([row(0), row(2)], ["a b  │ c  ", "wxyz │ d  "]);
}

#[test]
fn tables_line_up() {
    let source = "\
| Name | Count | Note |
| :--- | ---: | :---: |
| `a\\|b` | 7 | 中 |
long name | 1234567 | x
| only | two |
";
    let rope = Rope::from_str(source);
    let doc = MarkdownDocument::new(&rope, 0, None);
    let rows: Vec<String> = (0..5)
        .map(|row| doc.render_line(row, &rope, 0).text)
        .collect();
    let expected = [
        "Name      │   Count │ Note",
        "──────────┼─────────┼─────",
        "a\\|b      │       7 │  中 ",
        "long name │ 1234567 │  x  ",
        // 列数对不上，表格到此为止。
        "| only | two |",
    ];
    assert_eq!(rows, expected);
    let header = doc.render_line(0, &rope, 0);
    assert!(styled(&header).contains(&("Count", Bold)));
    // 点在补齐的空白上等于点在格子的边上。
    assert_eq!(header.source_byte(header.text.find("  Count").unwrap()), 9);
}

#[test]
fn task_markers_are_found_in_lists() {
    let marker = |source: &str| {
        let rope = Rope::from_str(source);
        MarkdownDocument::new(&rope, 0, None).task_marker(0, &rope)
    };
    let found = |is_done, range| Some(TaskMarker { is_done, range });
    assert_eq!(marker("- [ ] a"), found(false, 2..5));
    assert_eq!(marker("  * [X]"), found(true, 4..7));
    assert_eq!(marker("- [y] a"), None);
    assert_eq!(marker("- [x]a"), None);
    assert_eq!(marker("- 中文"), None);
    assert_eq!(marker("[x] a"), None);
}

#[test]
fn popups_wrap_text_but_not_code() {
    let markdown = "\
**one two** three four

---
- [link text](x) more

```go
	return a + b + c
```
";
    let text = lay_out(markdown, 14, 4);
    let lines: Vec<&str> = text.lines.iter().map(|line| line.text.as_str()).collect();
    let expected = [
        "one two three",
        "four",
        "",
        "──────────────",
        "• link text",
        "more",
        "",
        "\treturn a + b + c",
    ];
    assert_eq!(lines, expected);
    assert_eq!(text.width, 14);
    assert_eq!(styled(&text.lines[0]), [("one two", Bold)]);
    assert!(styled(&text.lines[7]).contains(&("return", Syntax(HighlightKind::KeywordControl))));

    // 浮窗只有内容那么宽，分隔线也是。
    let text = lay_out("ab\n\n---\n\nabcd\n", 80, 4);
    assert_eq!(text.width, 4);
    assert_eq!(text.lines[2].text, "────");
}

#[test]
fn popup_text_is_laid_out_once() {
    let mut cache = MarkdownTextCache::default();
    let mut is_new = |text: &str, width| cache.get(text, width, 4).1;
    assert!(is_new("alpha beta", 24));
    assert!(!is_new("alpha beta", 24));
    assert!(is_new("alpha beta", 32));
    assert!(is_new("alpha", 32));
}

#[test]
fn a_line_with_only_a_picture_shows_its_caption() {
    let cases = [
        ("![Main](img/a.png)", "Main", Some("/doc/img/a.png")),
        (
            "  ![](img/my%20pic.png)  ",
            "my pic.png",
            Some("/doc/img/my pic.png"),
        ),
        ("![说明](<a b.png> \"title\")", "说明", Some("/doc/a b.png")),
        ("![x](100%.png)", "x", Some("/doc/100%.png")),
        ("![x](/abs.png)", "x", Some("/abs.png")),
        (
            "<p align=\"center\"><img src=\"a.png\" alt=\"Logo\" width=\"9\"></p>",
            "Logo",
            Some("/doc/a.png"),
        ),
        ("<img src=\"img/b.png\">", "b.png", Some("/doc/img/b.png")),
        (
            "![x](https://a.b/c.png)",
            "x (online picture, not shown)",
            None,
        ),
    ];
    for (source, caption, path) in cases {
        let rope = Rope::from_str(source);
        let doc = MarkdownDocument::new(&rope, 0, None);
        let found = doc.pictures().first().unwrap_or_else(|| panic!("{source}"));
        assert_eq!(
            found.path("/doc".as_ref()),
            path.map(Into::into),
            "{source}"
        );
        assert_eq!(doc.render_line(0, &rope, 80).text, caption, "{source}");
    }

    // 夹在文字里的只留下说明。
    const BADGES: &str =
        r#"<a href="x"><img src="a.svg" alt="build"></a> <a href="y"><img src="b.svg"></a>"#;
    const CELLS: &str = r#"<td>Fast start</td><td><img src="a.png"></td>"#;
    let inline = [
        ("see ![a](b.png) here", "see a here"),
        ("[![a](b.png)](c)", "a"),
        ("![a](b.png) ![c](d.png)", "a c"),
        ("![]()", "![]()"),
        ("!a", "!a"),
        ("<b>bold</b>", "<b>bold</b>"),
        (BADGES, BADGES),
        (CELLS, CELLS),
    ];
    for (source, text) in inline {
        let rope = Rope::from_str(source);
        let doc = MarkdownDocument::new(&rope, 0, None);
        assert!(doc.pictures().is_empty(), "{source}");
        assert_eq!(doc.render_line(0, &rope, 80).text, text, "{source}");
    }
}

/// 能显示公式、但只能用字符的文档。
fn with_math(source: &str) -> (Rope, MarkdownDocument) {
    let rope = Rope::from_str(source);
    let doc = MarkdownDocument::new(&rope, 0, Some(Rc::default()));
    (rope, doc)
}

#[test]
fn dollars_around_a_formula_are_hidden() {
    const BROKEN: &str = r"$\frac{a}{b$";
    let cases: &[Case] = &[
        ("so $E = mc^2$.", "so E = mc².", &[]),
        ("质量$m$很大", "质量m很大", &[]),
        ("$$a^2$$ in text", "a² in text", &[]),
        ("**$x$**", "x", &[("x", Bold)]),
        ("`$x$`", "$x$", &[("$x$", Code)]),
        ("$5 and $10", "$5 and $10", &[]),
        ("$HOME/$PATH", "$HOME/$PATH", &[]),
        ("a $ b $ c", "a $ b $ c", &[]),
        (r"\$x\$", "$x$", &[]),
        ("$a_1$ and _b_", "a₁ and b", &[("b", Italic)]),
        (BROKEN, BROKEN, &[(BROKEN, Invalid)]),
    ];
    for (source, text, spans) in cases {
        let (rope, doc) = with_math(source);
        let line = doc.render_line(0, &rope, 80);
        assert_eq!(line.text, *text, "{source:?}");
        assert_eq!(styled(&line), *spans, "{source:?}");
    }
    assert_eq!(render("so $E$.", 0).text, "so $E$.");
}

#[test]
fn formulas_on_their_own_lines_are_found() {
    let source = "a\n$$x^2$$\n$$\nx +\ny\n$$\n$$\nnever closed\n\n$$ no $$ tail\n```math\nz\n\nw\n```\n```\n$$q$$\n```\n";
    let (rope, doc) = with_math(source);
    let found: Vec<(Range<usize>, &str)> = doc
        .math()
        .iter()
        .map(|math| (math.rows.clone(), math.latex.trim()))
        .collect();
    assert_eq!(found, [(1..2, "x^2"), (2..6, "x +\ny"), (10..15, "z\n\nw")]);
    assert_eq!(doc.source_rows(4), 2..6);
    assert_eq!(doc.source_rows(0), 0..1);
    // 公式盖在原文上面，原文先让开；没写完的照样显示。
    assert_eq!(doc.render_line(3, &rope, 80).text, "");
    assert_eq!(doc.render_line(7, &rope, 80).text, "never closed");

    for unfinished in [
        "$$",
        "$$\nx",
        "$$\nx\n",
        "$$$$",
        "```math\nx",
        "```math\n```",
    ] {
        let (_, doc) = with_math(unfinished);
        assert_eq!(doc.math(), [], "{unfinished:?}");
    }
}

#[test]
fn tables_leave_room_for_what_formulas_look_like() {
    let (rope, mut doc) = with_math("| a | b |\n|---|---|\n| $x^2$ | 1 |\n| long | 2 |\n");
    assert_eq!(doc.render_line(2, &rope, 80).text, "x²   │ 1  ");
    assert_eq!(doc.render_line(3, &rope, 80).text, "long │ 2  ");

    // 换成很大的格子，公式画成图片，只占一两格。
    doc.formulas.as_ref().unwrap().begin_frame(Some((60, 120)));
    doc.measure_again();
    let line = doc.render_line(2, &rope, 80);
    let columns: Vec<u32> = line
        .formulas(4, &Theme::default(), Style::default())
        .map(|(column, ..)| column)
        .collect();
    assert_eq!(columns, [0]);
    assert_eq!(line.text, "     │ 1  ");
}
