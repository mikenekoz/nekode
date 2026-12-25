use super::*;
use crate::kernel::editor::TypeName;
use crate::kernel::symbol_card::SymbolCard;
use std::collections::BTreeMap;

fn code(text: &str) -> CodeLine {
    CodeLine {
        text: text.to_string(),
        ..Default::default()
    }
}

/// 一行代码，其中的 `names` 是类型名，写在源码的第 100、101…… 个字符处。
fn linked(text: &str, names: &[&str]) -> CodeLine {
    let names = names.iter().zip(100..).map(|(name, at)| {
        let start = text.find(name).unwrap();
        TypeName {
            range: start..start + name.len(),
            at,
        }
    });
    CodeLine {
        type_names: names.collect(),
        ..code(text)
    }
}

fn row(place: &str, function: &str, count: usize, text: &str) -> UsageRow {
    UsageRow {
        place: place.to_string(),
        function: function.to_string(),
        declared: Some((PathBuf::from("rank.rs"), 7)),
        count,
        code: code(text),
    }
}

fn note(name: &str, summary: &str, comment: &str) -> TypeNote {
    TypeNote {
        name: name.to_string(),
        path: PathBuf::from("digest.rs"),
        summary: linked(summary, &[name]),
        comment: comment.to_string(),
        members: Vec::new(),
    }
}

fn field() -> HoverPopupState {
    HoverPopupState {
        description: Some(
            "```rust\nby_digest: HashMap<[u8; 32], ValueId, Global>\n```".to_string(),
        ),
        card: Some(SymbolCard {
            name: "by_digest".to_string(),
            path: PathBuf::from("values.rs"),
            signature: vec![linked(
                "by_digest: HashMap<Digest, ValueId>",
                &["Digest", "ValueId"],
            )],
            place: "values.rs:97".to_string(),
            ..Default::default()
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
    // 第一行里的类型名和下面列出来的一样能点。
    assert_eq!(link(&hover, 0, "ValueId"), None);
    let mut hover = hover;
    let types = vec![
        note("Value", "Value struct", "Docs."),
        note("ValueId", "ValueId(u64)", ""),
    ];
    hover.types.insert(0, types);
    let to = Some(HoverLink::Symbol {
        name: "ValueId".to_string(),
        path: PathBuf::from("digest.rs"),
        at: 100,
    });
    assert_eq!(link(&hover, 0, "ValueId"), to);
    assert_eq!(link(&hover, 0, "let"), None);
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
    let notes = ["A", "B", "A", "C", "D", "E", "F", "G"]
        .map(|name| note(name, &format!("{name} struct"), &long));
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
    let expected = ["A", "B", "C", "D", "E", "F"].map(|name| format!("{name} struct"));
    assert_eq!(names, expected.iter().collect::<Vec<_>>());
    let notes: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with(INDENT))
        .collect();
    assert_eq!(notes.len(), 12);
    assert!(notes[1].ends_with('…') && !notes[0].ends_with('…'));
}

/// `Entry` 有三个成员，其中 `ValueInfo` 能点。
fn entry(comment: &str) -> TypeNote {
    TypeNote {
        members: vec![
            linked("struct Entry {", &["Entry"]),
            linked("    info: ValueInfo,", &["ValueInfo"]),
            code("    ready: bool,"),
            code("}"),
        ],
        ..note("Entry", "Entry struct", comment)
    }
}

#[test]
fn the_members_of_a_fields_type_are_listed() {
    let mut hover = field();
    hover.usages = None;
    let id = note("ValueId", "ValueId(u64)", "A value.");
    hover.types = BTreeMap::from([(0, vec![id]), (1, vec![entry("What is held.")])]);
    let expected = [
        "ValueId(u64)",
        "    A value.",
        "",
        "What is held.",
        "struct Entry {",
        "    info: ValueInfo,",
        "    ready: bool,",
        "}",
    ];
    assert_eq!(shown(&hover, 80)[2..], expected);

    // 函数的类型只写一句话，没有注释的不写。
    hover.card.as_mut().unwrap().is_function = true;
    let expected = [
        "ValueId(u64)",
        "    A value.",
        "Entry struct",
        "    What is held.",
    ];
    assert_eq!(shown(&hover, 80)[2..], expected);
    hover.types.insert(1, vec![entry("")]);
    assert_eq!(shown(&hover, 80)[2..], expected[..2]);
}

#[test]
fn long_types_are_cut_and_only_a_few_are_listed() {
    let mut hover = field();
    hover.usages = None;
    let long = |name: &str| TypeNote {
        members: [vec![code("a line"); 60], vec![code("}")]].concat(),
        ..note(name, &format!("{name} struct"), "Docs.")
    };
    hover.types = BTreeMap::from([(0, ["A", "B", "C", "D"].map(long).to_vec())]);
    let lines = shown(&hover, 80);
    let count = |text: &str| lines.iter().filter(|line| *line == text).count();
    assert_eq!(
        (count("a line"), count("    … more"), count("}")),
        (3 * 14, 3, 3)
    );
    assert_eq!(lines[lines.len() - 2..], ["D struct", "    Docs."]);
    // 点 `… more` 和点类型名一样，进去看全部。
    let row = lines.iter().position(|line| line == "    … more").unwrap();
    let Some(HoverLink::Symbol { name, at: 100, .. }) = link(&hover, row, "… more") else {
        panic!("expected a link");
    };
    assert_eq!(name, "A");
}

/// 写着 `text` 的地方，点了去哪里。
fn link(hover: &HoverPopupState, row: usize, text: &str) -> Option<HoverLink> {
    let shown = lay_out(hover, 80, 4);
    let line = &shown.lines[row].text;
    let column = line[..line.find(text).unwrap()].width() as u32;
    let first = shown.link_at(row, column).map(|(link, _)| link.clone());
    let last = shown.link_at(row, column + text.width() as u32 - 1);
    assert_eq!(first.as_ref(), last.map(|(link, _)| link));
    first
}

#[test]
fn type_names_can_be_clicked() {
    let mut hover = field();
    hover.types.insert(3, vec![entry("")]);
    let to = |name: &str, path: &str, at| {
        let (name, path) = (name.to_string(), PathBuf::from(path));
        Some(HoverLink::Symbol { name, path, at })
    };
    assert_eq!(link(&hover, 0, "Digest"), to("Digest", "values.rs", 100));
    assert_eq!(link(&hover, 0, "ValueId"), to("ValueId", "values.rs", 101));
    assert_eq!(link(&hover, 0, "HashMap"), None);
    assert_eq!(link(&hover, 0, "values.rs"), None);
    let lines = shown(&hover, 80);
    let row = |text: &str| lines.iter().position(|line| line.contains(text)).unwrap();
    assert_eq!(
        link(&hover, row("ValueId(u64)"), "ValueId"),
        to("ValueId", "digest.rs", 100)
    );
    assert_eq!(
        link(&hover, row("info: "), "ValueInfo"),
        to("ValueInfo", "digest.rs", 100)
    );
    // 说的就是这个类型时，它自己的名字不用点。
    hover.card.as_mut().unwrap().name = "Digest".to_string();
    assert_eq!(link(&hover, 0, "Digest"), None);
}

#[test]
fn the_first_line_leads_back() {
    let level = |name: &str| HoverPopupState {
        name: Some(name.to_string()),
        ..field()
    };
    let mut hover = level("ValueInfo");
    hover.trail = vec![field(), level("Entry")];
    let lines = shown(&hover, 80);
    assert_eq!(lines[0], "by_digest › Entry › ValueInfo");
    assert!(lines[1].starts_with("──") && lines[2].ends_with("  values.rs:97"));
    assert_eq!(link(&hover, 0, "by_digest"), Some(HoverLink::Back(0)));
    assert_eq!(link(&hover, 0, "Entry"), Some(HoverLink::Back(1)));
    assert_eq!(link(&hover, 0, "ValueInfo"), None);
    let narrow = lay_out(&hover, 20, 4);
    assert_eq!(narrow.lines[0].text, "…Entry › ValueInfo");
}

#[test]
fn long_paths_do_not_push_the_current_file_aside() {
    let mut hover = field();
    hover.types.clear();
    let usages = hover.usages.as_mut().unwrap();
    usages
        .rows
        .push(row("…/wayland/pointer.c:510", "constrain", 3, "x"));
    usages.rows.push(row("a.c:7", "b", 1, "y"));
    let expected = [
        "   98  open    ×2  self.by_digest.get(1)",
        "  135  remove      self.by_digest.remove(1)",
        "  …/wayland/pointer.c:510  constrain  ×3  x",
        "  a.c:7                    b              y",
    ];
    assert_eq!(shown(&hover, 80)[3..7], expected);
}

#[test]
fn function_names_can_be_clicked() {
    let mut hover = field();
    let lines = shown(&hover, 80);
    let row = lines
        .iter()
        .position(|line| line.contains("remove  "))
        .unwrap();
    let to = Some(HoverLink::Symbol {
        name: "remove".to_string(),
        path: PathBuf::from("rank.rs"),
        at: 7,
    });
    // 只有函数名能点，后面代码里同样的词不能。
    assert_eq!(link(&hover, row, "remove"), to);
    assert_eq!(link(&hover, row, "by_digest"), None);
    hover.usages.as_mut().unwrap().rows[1].declared = None;
    assert_eq!(link(&hover, row, "remove"), None);
}

#[test]
fn an_untyped_attribute_shows_its_inferred_type_first() {
    let mut hover = field();
    hover.usages = None;
    hover.types.clear();
    hover
        .types
        .insert(0, vec![note("Entry", "Entry class", "What is held.")]);
    hover.code = Some("```python\nstats: Entry\n```".to_string());
    let card = hover.card.as_mut().unwrap();
    card.signature = vec![code("self.stats = make()")];
    assert_eq!(shown(&hover, 80)[0], "self.stats = make()  values.rs:97");
    hover.card.as_mut().unwrap().is_untyped = true;
    let lines = shown(&hover, 80);
    assert_eq!(
        lines[..2],
        ["stats: Entry  values.rs:97", "self.stats = make()"]
    );
    assert!(link(&hover, 0, "Entry").is_some());
    // 源码那行里的类名也能点。
    hover.card.as_mut().unwrap().signature = vec![code("self.stats = Entry(1)")];
    assert!(link(&hover, 1, "Entry").is_some());
}

#[test]
fn a_cut_class_has_no_closing_line() {
    let mut hover = field();
    hover.usages = None;
    let class = TypeNote {
        members: vec![code("    x: int"); 40],
        ..note("Entry", "Entry class", "")
    };
    hover.types = BTreeMap::from([(0, vec![class])]);
    let lines = shown(&hover, 80);
    assert_eq!(lines.last().unwrap(), "    … more");
    assert_eq!(
        lines.iter().filter(|line| *line == "    x: int").count(),
        15
    );
}
