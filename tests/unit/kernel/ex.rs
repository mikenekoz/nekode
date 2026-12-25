use super::*;

fn one(line: &str) -> ExLine {
    let mut lines = parse(line).unwrap_or_else(|error| panic!("{line}: {error:?}"));
    assert_eq!(lines.len(), 1, "{line}");
    lines.remove(0)
}

fn at(base: Base, offset: isize) -> Address {
    Address { base, offset }
}

fn command(line: &str) -> Ex {
    one(line).command
}

#[test]
fn names_can_be_cut_short() {
    let write = Ex::Write {
        path: None,
        force: false,
    };
    for line in ["w", "wr", "write", " : w "] {
        assert_eq!(command(line), write, "{line}");
    }
    assert_eq!(
        command("q!"),
        Ex::Quit {
            all: false,
            force: true
        }
    );
    assert_eq!(
        command("qa"),
        Ex::Quit {
            all: true,
            force: false
        }
    );
    assert_eq!(command("x"), Ex::Run(Command::SaveAndQuit));
    assert_eq!(command("nohl"), Ex::StopHighlighting);
}

#[test]
fn a_commit_can_be_named_in_any_way_git_understands() {
    assert_eq!(command("review"), Ex::Review(None));
    for name in ["8ed45dd", "HEAD~2", "v1.0^", "feature/a-b"] {
        let wanted = Ex::Review(Some(name.to_string()));
        assert_eq!(command(&format!("review {name} ")), wanted);
        assert_eq!(command(&format!("rev {name}")), wanted);
    }
    assert!(!command("review HEAD").changes_text());
}

#[test]
fn every_name_in_the_list_is_understood() {
    for name in NAMES {
        for word in [name.short, name.long] {
            let found = find_name(word).map(|found| found.label);
            assert_eq!(found, Some(name.label), "{word}");
        }
    }
}

#[test]
fn ranges_are_read() {
    let line = |number| at(Base::Line(number), 0);
    let current = |offset| at(Base::Current, offset);
    let last = at(Base::Last, 0);
    for (text, rows) in [
        ("d", Rows::Unsaid),
        ("5d", Rows::One(line(5))),
        ("10,20d", Rows::Span(line(10), line(20))),
        ("%d", Rows::Span(line(1), last.clone())),
        (".,$d", Rows::Span(current(0), last)),
        (".,.+3d", Rows::Span(current(0), current(3))),
        (".,+3d", Rows::Span(current(0), current(3))),
        (
            "'<,'>d",
            Rows::Span(at(Base::Mark('<'), 0), at(Base::Mark('>'), 0)),
        ),
        (
            "/a b/;?c?-1d",
            Rows::Span(
                at(
                    Base::Pattern {
                        pattern: "a b".into(),
                        forward: true,
                    },
                    0,
                ),
                at(
                    Base::Pattern {
                        pattern: "c".into(),
                        forward: false,
                    },
                    -1,
                ),
            ),
        ),
    ] {
        assert_eq!(one(text).rows, rows, "{text}");
    }
    assert_eq!(one("42").command, Ex::Goto);
}

#[test]
fn replacements_are_read_as_they_are_typed() {
    let read = |line| match command(line) {
        Ex::Substitute(Some(substitute)) => substitute,
        other => panic!("{line}: {other:?}"),
    };
    assert_eq!(read("s/old").template, None);
    assert_eq!(read("s/old/").template.as_deref(), Some(""));
    assert_eq!(read("s/old/new").template.as_deref(), Some("new"));
    let whole = read("%s/a\\/b/c|d/gic");
    assert_eq!(whole.pattern, "a/b");
    assert_eq!(whole.template.as_deref(), Some("c|d"));
    assert!(whole.every_match && whole.ignore_case && whole.confirms && !whole.counts);
    assert!(read("s#/usr#/opt#n").counts);
    assert_eq!(command("s"), Ex::Substitute(None));
    assert_eq!(command("&&"), Ex::Substitute(None));
}

#[test]
fn lines_can_be_deleted_copied_and_moved() {
    let operate = |operator, register, count, times| Ex::Operate {
        operator,
        register,
        count,
        times,
    };
    assert_eq!(command("d"), operate(Operator::Delete, UNNAMED, None, 1));
    assert_eq!(command("d a 3"), operate(Operator::Delete, 'a', Some(3), 1));
    assert_eq!(command("y +"), operate(Operator::Yank, '+', None, 1));
    assert_eq!(command(">>"), operate(Operator::Indent, UNNAMED, None, 2));
    assert_eq!(
        command("pu! b"),
        Ex::Put {
            register: 'b',
            before: true
        }
    );
    let to = at(Base::Last, 0);
    assert_eq!(command("t$"), Ex::Transfer { to, copies: true });
    let to = at(Base::Line(0), 0);
    assert_eq!(command("m0"), Ex::Transfer { to, copies: false });
}

#[test]
fn paths_keep_their_spaces() {
    let edit = |path: &str| Ex::Edit {
        path: Some(path.to_string()),
        force: false,
    };
    assert_eq!(command("e src/main.rs"), edit("src/main.rs"));
    assert_eq!(command("e my\\ notes.md"), edit("my notes.md"));
}

#[test]
fn bars_separate_commands() {
    let lines = parse("%s/a/b/g | w").unwrap();
    assert_eq!(lines.len(), 2);
    assert!(matches!(lines[1].command, Ex::Write { .. }));
}

#[test]
fn mistakes_are_named() {
    assert_eq!(parse("wirte"), Err(ExError::Unknown("wirte".to_string())));
    assert_eq!(parse(""), Err(ExError::Unknown(String::new())));
    assert!(matches!(parse("!ls"), Err(ExError::Invalid(_))));
    assert!(matches!(parse("m"), Err(ExError::Invalid(_))));
    assert!(matches!(parse("w | wirte"), Err(ExError::Unknown(_))));
}
