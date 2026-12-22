use super::*;

fn text_only(latex: &str, is_display: bool) -> FormulaView {
    let formulas = Formulas::default();
    match is_display {
        true => formulas.display(latex, 80),
        false => formulas.inline(latex),
    }
}

fn rows(view: FormulaView) -> Vec<String> {
    match view {
        FormulaView::Text(rows) => rows.iter().map(|row| row.trim_end().to_string()).collect(),
        view => panic!("{view:?}"),
    }
}

#[test]
fn formulas_become_characters_without_pictures() {
    let cases = [
        ("E = mc^2", "E = mc²"),
        (r"\alpha_i \le \beta", "αᵢ ≤ β"),
        (r"\frac{a+b}{c}", "(a + b)/c"),
        (r"\sqrt{x}", "√x"),
        (r"\text{准确率} \times 100\%", "准确率 × 100%"),
    ];
    for (latex, expected) in cases {
        assert_eq!(rows(text_only(latex, false)), [expected], "{latex}");
    }
    assert_eq!(
        rows(text_only(r"x = \frac{a+b}{c}", true)),
        ["    a + b", "x = ─────", "      c"]
    );
}

#[test]
fn broken_formulas_say_what_is_wrong() {
    for is_display in [true, false] {
        let view = text_only(r"\frac{a}{b", is_display);
        assert!(
            matches!(&view, FormulaView::Invalid(error) if !error.is_empty()),
            "{view:?}"
        );
    }
    let long = "x".repeat(MAX_LEN + 1);
    assert!(matches!(text_only(&long, true), FormulaView::Invalid(_)));
}

#[test]
fn text_wider_than_the_page_stays_source() {
    let formulas = Formulas::default();
    let wide = formulas.display("a + b + c + d + e", 10);
    assert!(matches!(wide, FormulaView::Source), "{wide:?}");
}

#[test]
fn pictures_fill_whole_cells() {
    const CELL: (u16, u16) = (16, 34);
    let formulas = Formulas::default();
    formulas.begin_frame(Some(CELL));
    let latex = r"\sum_{i=1}^{n} \frac{x_i}{2}";
    let FormulaView::Pixels(wide) = formulas.display(latex, 80) else {
        panic!("not a picture");
    };
    let image = wide.draw(CELL, (200, 100, 50)).expect("drawn");
    assert_eq!((image.cols, image.rows), (wide.place.cols, wide.place.rows));
    assert!(image.rows >= 3, "{image:?}");

    let FormulaView::Pixels(narrow) = formulas.display(latex, 5) else {
        panic!("not a picture");
    };
    assert_eq!(narrow.place.cols, 5);
    assert!(narrow.place.rows <= wide.place.rows);
}

#[test]
fn formulas_too_small_to_read_use_characters() {
    let formulas = Formulas::default();
    let shape = |cell, latex: &str| {
        formulas.begin_frame(Some(cell));
        match formulas.inline(latex) {
            FormulaView::Pixels(formula) => Some(formula.place.rows),
            FormulaView::Text(_) => None,
            view => panic!("{view:?}"),
        }
    };
    assert_eq!(shape((16, 34), r"\frac{a+b}{c}"), Some(1));
    assert_eq!(shape((16, 34), r"\frac{\frac{a}{b}}{c}"), None);
    assert_eq!(shape((8, 17), "E = mc^2"), None);

    formulas.begin_frame(Some((16, 34)));
    let FormulaView::Pixels(formula) = formulas.inline("x") else {
        panic!("not a picture");
    };
    formulas.use_text(&formula.formula.source);
    assert_eq!(rows(formulas.inline("x")), ["x"]);
}

#[test]
fn nesting_without_end_is_survived() {
    // 后台线程的栈比主线程小，测试也跑在这样的线程上。
    let formulas = Formulas::default();
    formulas.begin_frame(Some((16, 34)));
    let patterns = [
        (r"\sqrt{", "}"),
        ("{", "}"),
        ("x^{", "}"),
        (r"\left(", r"\right)"),
    ];
    for (open, close) in patterns {
        for depth in [50, 200, 400] {
            let latex = open.repeat(depth) + "x" + &close.repeat(depth);
            for view in [formulas.display(&latex, 80), formulas.inline(&latex)] {
                if let FormulaView::Pixels(formula) = view {
                    formula.draw((16, 34), (0, 0, 0));
                    formula.formula.text();
                }
            }
        }
    }
}

#[test]
fn a_page_with_very_many_formulas_is_laid_out_once() {
    let formulas = Formulas::default();
    let frame = |count: usize| -> Vec<Arc<Formula>> {
        formulas.begin_frame(Some((16, 34)));
        let shown = (0..count).map(|n| match formulas.display(&format!("x_{{{n}}}"), 80) {
            FormulaView::Pixels(shown) => shown.formula,
            view => panic!("{view:?}"),
        });
        shown.collect()
    };
    let first = frame(MAX_KNOWN * 2);
    let second = frame(MAX_KNOWN * 2);
    assert!(first.iter().zip(&second).all(|(a, b)| Arc::ptr_eq(a, b)));

    // 换了一篇，前一篇的就不留了。
    frame(3);
    frame(3);
    assert_eq!(formulas.known.borrow().len(), 3);
}
