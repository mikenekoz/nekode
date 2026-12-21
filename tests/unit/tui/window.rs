use super::*;

fn written(status: &mut WindowStatus, title: &str, progress: Option<Progress>) -> String {
    let mut out = Vec::new();
    status.update(&mut out, title, progress).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn only_changes_are_written() {
    let mut status = WindowStatus::new(true);
    assert_eq!(
        written(&mut status, "a.rs", Some(Progress::Percent(40))),
        "\x1b]2;a.rs\x1b\\\x1b]9;4;1;40\x1b\\"
    );
    assert_eq!(
        written(&mut status, "a.rs", Some(Progress::Percent(40))),
        ""
    );
    assert_eq!(written(&mut status, "a.rs", None), "\x1b]9;4;0\x1b\\");
}

#[test]
fn progress_is_never_sent_to_terminals_that_would_show_it_as_a_notification() {
    let mut status = WindowStatus::new(false);
    let out = written(&mut status, "a.rs", Some(Progress::Busy));
    assert_eq!(out, "\x1b]2;a.rs\x1b\\");
}

#[test]
fn control_characters_cannot_escape_the_title() {
    let mut status = WindowStatus::new(false);
    let out = written(&mut status, "a\x1b]52;c;eA==\x07\u{9c}.rs", None);
    assert_eq!(out, "\x1b]2;a]52;c;eA==.rs\x1b\\");
}
