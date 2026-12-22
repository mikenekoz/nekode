use super::*;

const CODE: &str = "fn a() {\n    one();\n}\n\nfn b() {\n    two();\n}\n";

fn place(text: &str, rows: Range<usize>) -> (Place, Rope) {
    let text = Rope::from_str(text);
    (Place::new("a.rs".into(), Side::Now, &text, rows), text)
}

fn add(notes: &mut Notes, side: Side, rows: Range<usize>) {
    let (mut place, text) = place(CODE, rows);
    place.side = side;
    notes.add(vec![(place, text)]);
}

fn write(notes: &mut Notes, text: &str) {
    notes.edit(|value, cursor| {
        text_input::insert(value, cursor, text);
        true
    });
}

fn written(notes: &Notes) -> &str {
    &notes.writing().unwrap().0.text
}

/// 只有一处代码的一条批注，文件变成 `text` 之后它在哪几行、有没有改动。
fn followed(rows: Range<usize>, steps: &[&str]) -> (Range<usize>, bool) {
    let mut notes = Notes::default();
    add(&mut notes, Side::Now, rows);
    for text in steps {
        notes.follow(Path::new("a.rs"), &Rope::from_str(text));
    }
    let place = &notes.all()[0].places[0];
    (place.rows.clone(), place.is_changed)
}

#[test]
fn a_place_moves_with_its_code() {
    assert_eq!(followed(4..7, &[&format!("//\n//\n{CODE}")]), (6..9, false));
    assert_eq!(
        followed(4..7, &["fn b() {\n    two();\n}\n"]),
        (0..3, false)
    );
    // 整段挪到了别处。
    let swapped = "fn b() {\n    two();\n}\n\nfn a() {\n    one();\n}\n";
    assert_eq!(followed(0..3, &[swapped]), (4..7, false));
    assert_eq!(followed(4..7, &[swapped]), (0..3, false));
}

#[test]
fn changed_code_is_marked_until_it_comes_back() {
    let edited = CODE.replace("one", "three");
    assert_eq!(followed(0..3, &[&edited]), (0..3, true));
    assert_eq!(followed(4..7, &[&edited]), (4..7, false));
    let below = format!("//\n{edited}");
    assert_eq!(followed(0..3, &[&edited, &below]), (1..4, true));
    assert_eq!(followed(0..3, &[&edited, &below, CODE]), (0..3, false));
    // 文件没了。
    assert_eq!(followed(4..7, &[""]), (0..1, true));
    assert_eq!(followed(4..7, &["", CODE]), (4..7, false));
}

#[test]
fn an_identical_line_elsewhere_is_not_the_same_code() {
    // 第 3 行的 `}` 改掉了，第 7 行那个本来就在。
    let edited = CODE.replacen("}\n", "} // end\n", 1);
    assert_eq!(followed(2..3, &[&edited]), (2..3, true));
    // 剪走之后贴了两处，取最近的。
    let cut = CODE.replacen("fn a() {", "gone", 1);
    let pasted = cut.replacen("}\n", "fn a() {\n}\n", 1) + "fn a() {\n";
    assert_eq!(followed(0..1, &[&cut, &pasted]), (2..3, false));
}

#[test]
fn code_from_before_the_change_stays_put() {
    let mut notes = Notes::default();
    add(&mut notes, Side::Before, 4..7);
    let changed = notes.follow(Path::new("a.rs"), &Rope::from_str("other\n"));
    assert!(!changed);
    let place = &notes.all()[0].places[0];
    assert_eq!((place.rows.clone(), place.is_changed), (4..7, false));
}

#[test]
fn later_places_put_their_number_where_the_text_is_being_written() {
    let mut notes = Notes::default();
    add(&mut notes, Side::Before, 0..3);
    assert_eq!(written(&notes), "");
    write(&mut notes, "照着改");
    notes.edit(|value, cursor| text_input::move_left(value, cursor));
    add(&mut notes, Side::Now, 4..7);
    assert_eq!(written(&notes), "照着 [2] 改");
    write(&mut notes, "x");
    assert_eq!(written(&notes), "照着 [2] x改");
    // 同一处再加一次只是提到它。
    add(&mut notes, Side::Before, 0..3);
    assert_eq!(written(&notes), "照着 [2] x [1] 改");
    assert_eq!(notes.all()[0].places.len(), 2);
}

#[test]
fn places_added_together_are_only_mentioned_later() {
    let both = |rows: [Range<usize>; 2]| rows.map(|rows| place(CODE, rows)).to_vec();
    let mut notes = Notes::default();
    notes.add(both([0..1, 2..3]));
    assert_eq!(written(&notes), "");
    notes.add(both([4..5, 5..6]));
    assert_eq!(written(&notes), "[3] [4] ");
}

#[test]
fn removing_a_place_renumbers_the_text() {
    let mut notes = Notes::default();
    for row in 0..3 {
        add(&mut notes, Side::Now, row..row + 1);
    }
    notes.edit(|value, cursor| {
        *value = "丢了 [1] 的检查，照 [2] 和 [3] 写，list[2] 不动".to_string();
        *cursor = value.find(" 写").unwrap();
        true
    });
    notes.remove_writing_place(1);
    assert_eq!(
        written(&notes),
        "丢了 [1] 的检查，照 和 [2] 写，list[2] 不动"
    );
    write(&mut notes, "|");
    assert!(written(&notes).contains("和 [2]| 写"));
    assert_eq!(notes.all()[0].places.len(), 2);
}

#[test]
fn a_draft_is_kept_until_it_is_finished() {
    let mut notes = Notes::default();
    add(&mut notes, Side::Now, 0..1);
    assert_eq!(notes.save(), Err("Write something first"));
    write(&mut notes, "还没写完");
    notes.close();
    assert!(notes.writing().is_none() && notes.all()[0].is_draft);

    // 再加代码时接着写它。
    add(&mut notes, Side::Now, 1..2);
    assert_eq!(notes.all().len(), 1);
    assert_eq!(written(&notes), "还没写完 [2] ");
    assert_eq!(notes.save(), Ok(()));
    assert_eq!(notes.all()[0].text, "还没写完 [2]");
    assert!(!notes.all()[0].is_draft);

    // 存好之后就是新的一条了；什么都没写、代码也去掉了的不留。
    add(&mut notes, Side::Now, 2..3);
    assert_eq!(notes.all().len(), 2);
    notes.remove_writing_place(0);
    notes.close();
    assert_eq!(notes.all().len(), 1);

    // 存好的改空了，又成了草稿。
    let id = notes.all()[0].id;
    notes.open(id);
    notes.edit(|value, cursor| {
        value.clear();
        *cursor = 0;
        true
    });
    notes.close();
    assert!(notes.all()[0].is_draft);
}

#[test]
fn notes_follow_a_renamed_folder() {
    let text = Rope::from_str(CODE);
    let mut notes = Notes::default();
    for side in [Side::Before, Side::Now] {
        let place = Place::new("/w/src/a.rs".into(), side, &text, 0..1);
        notes.add(vec![(place, text.clone())]);
    }
    notes.rename(Path::new("/w/src"), Path::new("/w/lib"));
    let paths = notes.all()[0].places.iter().map(|place| &place.path);
    // 改动前的代码还在原来的名字下。
    assert!(paths.eq([Path::new("/w/src/a.rs"), Path::new("/w/lib/a.rs")]));
    notes.rename(Path::new("/w/lib/a.rs"), Path::new("/w/lib/b.rs"));
    assert!(notes.followed().eq([Path::new("/w/lib/b.rs")]));
}

#[test]
fn overlapping_marks_show_the_one_that_starts_there() {
    let mut notes = Notes::default();
    for rows in [0..7, 4..7] {
        add(&mut notes, Side::Now, rows);
        write(&mut notes, "x");
        notes.save().unwrap();
    }
    let start = |row| {
        let mark = notes.mark_at(Path::new("a.rs"), Side::Now, row);
        mark.map(|mark| mark.rows.start)
    };
    assert_eq!(
        [start(0), start(3), start(4), start(6)],
        [0, 0, 4, 4].map(Some)
    );
    assert_eq!(start(7), None);
    assert_eq!(notes.mark_at(Path::new("a.rs"), Side::Before, 0), None);
}

fn label(path: &Path) -> String {
    path.display().to_string()
}

#[test]
fn the_summary_puts_the_text_first_and_the_code_after() {
    let mut notes = Notes::default();
    add(&mut notes, Side::Before, 0..3);
    write(&mut notes, "改动后丢了 [1] 的检查，照");
    add(&mut notes, Side::Now, 4..5);
    write(&mut notes, "的写法补回来");
    notes.save().unwrap();
    add(&mut notes, Side::Now, 5..6);
    write(&mut notes, "改个名字");
    notes.save().unwrap();
    add(&mut notes, Side::Now, 6..7);
    notes.close();

    let expected = "请参考以下我的review结果：

1. 改动后丢了 [1] 的检查，照 [2] 的写法补回来

[1] a.rs:1-3（改动前）
```rust
fn a() {
    one();
}
```
[2] a.rs:5
```rust
fn b() {
```

2. 改个名字

a.rs:6
```rust
    two();
```
";
    assert_eq!(summary(notes.all(), label), expected);
    assert_eq!(summary_count(notes.all()), 2, "drafts are left out");

    notes.follow(Path::new("a.rs"), &Rope::from_str("\nfn b() {\n"));
    let text = summary(notes.all(), label);
    assert!(text.contains("[2] a.rs:2\n"), "{text}");
    assert!(text.contains("（已改动，下面是原来的代码）\n```rust\n    two();\n"));
}

#[test]
fn long_code_is_cut_and_fences_do_not_clash() {
    let line = |n: usize| format!("line {n}\n");
    let long: String = (1..=40).map(line).collect();
    let mut notes = Notes::default();
    let (long, text) = place(&long, 0..40);
    notes.add(vec![(long, text)]);
    write(&mut notes, "x");
    notes.save().unwrap();
    let cut = summary(notes.all(), label);
    let expected = "line 10\n……（省略 25 行）……\nline 36\n";
    assert!(cut.contains(expected), "{cut}");
    assert!(cut.contains("a.rs:1-40\n") && cut.ends_with("line 40\n```\n"));

    let mut notes = Notes::default();
    let (fenced, text) = place("/// ```\n/// a();\n/// ```\n", 0..3);
    notes.add(vec![(fenced, text)]);
    write(&mut notes, "x");
    notes.save().unwrap();
    let text = summary(notes.all(), label);
    assert!(
        text.ends_with("````rust\n/// ```\n/// a();\n/// ```\n````\n"),
        "{text}"
    );
}
