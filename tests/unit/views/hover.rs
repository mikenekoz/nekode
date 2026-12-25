use super::*;
use crate::kernel::symbol_card::SymbolCard;
use std::collections::BTreeMap;

fn code(text: &str) -> CodeLine {
    CodeLine {
        text: text.to_string(),
        highlights: Vec::new(),
    }
}

fn row(place: &str, function: &str, count: usize, text: &str) -> UsageRow {
    UsageRow {
        place: place.to_string(),
        function: function.to_string(),
        count,
        code: code(text),
    }
}

fn note(name: &str, summary: &str, comment: &str) -> TypeNote {
    TypeNote {
        name: name.to_string(),
        summary: summary.to_string(),
        comment: comment.to_string(),
    }
}

fn field() -> HoverPopupState {
    HoverPopupState {
        description: Some(
            "```rust\nby_digest: HashMap<[u8; 32], ValueId, Global>\n```".to_string(),
        ),
        card: Some(SymbolCard {
            signature: vec![code("by_digest: HashMap<Digest, ValueId>")],
            place: "values.rs:97".to_string(),
            comment: String::new(),
        }),
        types: BTreeMap::from([
            (
                2,
                vec![note(
                    "ValueId",
                    "ValueId(u64)",
                    "A value of one rank.\n\nMore.",
                )],
            ),
            (
                1,
                vec![note(
                    "Digest",
                    "Digest = [u8; 32]",
                    "What it is\ncomputed from.",
                )],
            ),
        ]),
        usages: Some(Usages {
            total: 9,
            rows: vec![
                row("98", "open", 2, "self.by_digest.get(1)"),
                row("135", "remove", 1, "self.by_digest.remove(1)"),
            ],
            in_tests: 5,
            more: 1,
            is_partial: false,
        }),
        ..Default::default()
    }
}

fn shown(hover: &HoverPopupState, width: u16) -> Vec<String> {
    let text = lay_out(hover, width, 4);
    let widest = text.lines.iter().map(|line| line.text.width()).max();
    assert_eq!(widest, Some(text.width.into()));
    assert!(text.width <= width);
    text.lines.into_iter().map(|line| line.text).collect()
}

#[test]
fn a_field_shows_what_it_is_what_its_types_mean_and_where_it_is_used() {
    let rule = "─".repeat(49);
    let expected = [
        "by_digest: HashMap<Digest, ValueId>  values.rs:97",
        &rule,
        "Digest = [u8; 32]",
        "    What it is computed from.",
        "ValueId(u64)",
        "    A value of one rank.",
        &rule,
        "Used in 9 places",
        "   98  open    ×2  self.by_digest.get(1)",
        "  135  remove      self.by_digest.remove(1)",
        "  +1 more, +5 in tests",
    ];
    assert_eq!(shown(&field(), 80), expected);
}

#[test]
fn a_narrow_popup_puts_the_place_on_its_own_line_and_cuts_long_ones() {
    let lines = shown(&field(), 40);
    assert_eq!(
        lines[..2],
        ["by_digest: HashMap<Digest, ValueId>", "values.rs:97"]
    );
    assert!(lines.contains(&"   98  open    ×2  self.by_digest.get(1)".to_string()));
    assert!(
        lines.contains(&"  135  remove      self.by_digest.remov…".to_string()),
        "{lines:#?}"
    );
}

#[test]
fn usages_found_while_indexing_say_so() {
    let mut hover = field();
    hover.usages.as_mut().unwrap().is_partial = true;
    let title = "Used in 9 places so far, still indexing".to_string();
    assert!(shown(&hover, 80).contains(&title));
}

#[test]
fn a_local_variable_shows_what_the_server_says() {
    let hover = HoverPopupState {
        description: Some("```rust\nlet id: ValueId\n```".to_string()),
        card: Some(SymbolCard {
            place: "values.rs:133".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(shown(&hover, 80), ["let id: ValueId  values.rs:133"]);
}

#[test]
fn the_server_knows_the_docs_better_than_the_source() {
    let mut hover = field();
    hover.types.clear();
    hover.usages = Some(Usages::default());
    let card = hover.card.as_mut().unwrap();
    card.comment = "From the source.".to_string();
    assert_eq!(shown(&hover, 80)[1..], ["From the source."]);
    hover.docs = Some("From the server.".to_string());
    assert_eq!(shown(&hover, 80)[1..], ["From the server."]);
    hover.problems = Some("unused field".to_string());
    let lines = shown(&hover, 80);
    assert_eq!(lines[0], "unused field");
    assert!(lines[2].ends_with("  values.rs:97"), "{lines:#?}");
}

#[test]
fn only_the_first_types_are_shown_and_long_comments_are_cut() {
    let mut hover = field();
    hover.usages = None;
    let long = "word ".repeat(60);
    let notes = ["A", "B", "A", "C", "D"].map(|name| note(name, &format!("{name} struct"), &long));
    hover.types = notes
        .into_iter()
        .map(|note| vec![note])
        .enumerate()
        .collect();
    let lines = shown(&hover, 120);
    let names: Vec<_> = lines
        .iter()
        .filter(|line| line.ends_with(" struct"))
        .collect();
    assert_eq!(names, ["A struct", "B struct", "C struct"]);
    let notes: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with(INDENT))
        .collect();
    assert_eq!(notes.len(), 6);
    assert!(notes[1].ends_with('…') && !notes[0].ends_with('…'));
}
