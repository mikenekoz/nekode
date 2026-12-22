use super::*;

fn span(start: usize, end: usize, new: Option<&str>) -> PreviewSpan<'_> {
    PreviewSpan { start, end, new }
}

#[test]
fn new_text_takes_the_place_of_the_old() {
    let spans = [span(0, 3, Some("longer")), span(4, 7, Some("x"))];
    let line = PreviewLine::new("foo foo end", &spans);
    assert_eq!(line.text, "longer x end");
    assert_eq!(line.origin_of(2), (Origin::New, 0));
    assert_eq!(line.origin_of(6), (Origin::Kept, 3));
    assert_eq!(line.origin_of(9), (Origin::Kept, 8));
}

#[test]
fn what_will_be_deleted_stays_visible() {
    let line = PreviewLine::new("foo bar", &[span(0, 4, Some(""))]);
    assert_eq!(line.text, "foo bar");
    assert_eq!(line.origin_of(1), (Origin::Gone, 1));
}

#[test]
fn a_match_is_marked_before_the_new_text_is_typed() {
    let line = PreviewLine::new("foo bar", &[span(4, 7, None)]);
    assert_eq!(line.origin_of(5), (Origin::Found, 5));
}

#[test]
fn line_breaks_are_drawn_on_the_same_row() {
    let line = PreviewLine::new("a,b", &[span(1, 2, Some("\n"))]);
    assert_eq!(line.text, "a↵b");
}
