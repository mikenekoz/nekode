use super::*;

fn keys(text: &str) -> Vec<Step> {
    text.chars().map(typed).collect()
}

fn record(input: &mut VimInput, name: char, text: &str) {
    input.start_recording(name);
    keys(text).into_iter().for_each(|step| input.record(step));
    input.record(typed('q'));
    input.stop_recording();
}

/// 放完为止，看都按了什么。
fn played(input: &mut VimInput) -> String {
    let mut text = String::new();
    while let Some(step) = input.next_step() {
        let Step::Key(KeyEvent {
            code: KeyCode::Char(ch),
            ..
        }) = step
        else {
            panic!("only letters here");
        };
        text.push(ch);
    }
    text
}

fn nothing(_: char) -> Option<String> {
    None
}

#[test]
fn a_macro_is_played_as_often_as_asked() {
    let mut input = VimInput::default();
    record(&mut input, 'a', "xy");
    input.play('a', 3, nothing);
    assert_eq!(played(&mut input), "xyxyxy");
    input.play('@', 1, nothing);
    assert_eq!(played(&mut input), "xy");
}

#[test]
fn a_capital_letter_adds_to_a_macro() {
    let mut input = VimInput::default();
    record(&mut input, 'a', "x");
    record(&mut input, 'A', "y");
    input.play('a', 1, nothing);
    assert_eq!(played(&mut input), "xy");
}

#[test]
fn a_macro_inside_a_macro_runs_before_the_rest() {
    let mut input = VimInput::default();
    record(&mut input, 'a', "x");
    record(&mut input, 'b', "12");
    input.play('b', 1, nothing);
    assert!(input.next_step().is_some());
    input.play('a', 1, nothing);
    assert_eq!(played(&mut input), "x2");
}

#[test]
fn a_macro_that_ends_with_itself_does_not_pile_up() {
    let mut input = VimInput::default();
    record(&mut input, 'a', "x");
    input.play('a', 1, nothing);
    for _ in 0..1000 {
        assert!(input.next_step().is_some());
        input.play('a', 1, nothing);
    }
    assert_eq!(input.playing.len(), 1);
}

#[test]
fn copied_text_can_be_played() {
    let mut input = VimInput::default();
    input.play('c', 1, |name| Some(format!("d{name}")));
    assert_eq!(played(&mut input), "dc");
}

#[test]
fn what_is_played_is_not_recorded_again() {
    let mut input = VimInput::default();
    record(&mut input, 'a', "xyz");
    input.start_recording('b');
    keys("@a").into_iter().for_each(|step| input.record(step));
    input.play('a', 1, nothing);
    while let Some(step) = input.next_step() {
        if input.is_playing() {
            input.record(step);
        }
    }
    input.record(typed('q'));
    input.stop_recording();
    input.play('b', 1, nothing);
    assert_eq!(played(&mut input), "@a");
}
