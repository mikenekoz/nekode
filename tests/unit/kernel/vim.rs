use super::*;

fn press(keys: &mut VimKeys, text: &str, mode: VimMode) -> Vec<Command> {
    let mut commands = Vec::new();
    for ch in text.chars() {
        commands.extend(keys.press(&Key::simple(KeyCode::Char(ch)), mode).unwrap());
    }
    commands
}

fn normal(text: &str) -> Vec<Command> {
    press(&mut VimKeys::default(), text, VimMode::Normal)
}

fn edit(operator: Operator, target: Target, count: usize) -> Vec<Command> {
    vec![Command::Edit(Edit {
        operator,
        target,
        count,
        register: Some(UNNAMED),
    })]
}

#[test]
fn an_operator_waits_for_what_to_act_on() {
    let mut keys = VimKeys::default();
    assert!(press(&mut keys, "2d", VimMode::Normal).is_empty());
    assert!(keys.is_waiting());
    assert_eq!(keys.pressed(), "2d");
    let object = Object::Word { big: false };
    let target = Target::Object {
        object,
        around: false,
    };
    assert_eq!(
        press(&mut keys, "iw", VimMode::Normal),
        edit(Operator::Delete, target, 2)
    );
    assert!(!keys.is_waiting());
}

#[test]
fn counts_before_and_after_the_operator_multiply() {
    let word = Motion::Word {
        forward: true,
        end: false,
        big: false,
    };
    assert_eq!(
        normal("2d3w"),
        edit(Operator::Delete, Target::Motion(word), 6)
    );
    assert_eq!(normal("3dd"), edit(Operator::Delete, Target::Rows, 3));
    assert_eq!(
        normal("99999999999dd"),
        edit(Operator::Delete, Target::Rows, MAX_COUNT)
    );
}

#[test]
fn an_unfinished_command_can_be_dropped() {
    let mut keys = VimKeys::default();
    press(&mut keys, "d", VimMode::Normal);
    assert_eq!(
        keys.press(&Key::simple(KeyCode::Esc), VimMode::Normal),
        Some(Vec::new())
    );
    assert!(!keys.is_waiting());
    // 没有按到一半时，`Esc` 另有用处。
    assert_eq!(
        keys.press(&Key::simple(KeyCode::Esc), VimMode::Normal),
        None
    );
    assert!(press(&mut keys, "dQ", VimMode::Normal).is_empty());
    assert!(!keys.is_waiting());
}

#[test]
fn keys_with_ctrl_and_arrows_are_left_alone() {
    let mut keys = VimKeys::default();
    let others = [
        Key::ctrl(KeyCode::Char('d')),
        Key::ctrl(KeyCode::Char('s')),
        Key::simple(KeyCode::Up),
        Key::simple(KeyCode::PageDown),
        Key::simple(KeyCode::F(12)),
    ];
    for key in others {
        assert_eq!(keys.press(&key, VimMode::Normal), None, "{key:?}");
    }
    assert_eq!(
        keys.press(&Key::simple(KeyCode::Char('d')), VimMode::Insert),
        None
    );
}

#[test]
fn chinese_punctuation_counts_as_the_key_it_is_on() {
    assert_eq!(
        normal("："),
        vec![Command::Vim(VimCommand::CommandLine { rows: None })]
    );
    assert_eq!(normal("ci（"), normal("ci("));
    assert_eq!(normal("》》"), normal(">>"));
    // 要打出来的字，是什么就是什么。
    let replace = VimCommand::Replace {
        ch: '，', count: 1
    };
    assert_eq!(normal("r，"), vec![Command::Vim(replace)]);
}

#[test]
fn a_search_for_a_character_can_be_repeated_both_ways() {
    let mut keys = VimKeys::default();
    press(&mut keys, "tx", VimMode::Normal);
    let find = |forward| {
        let motion = Motion::Find {
            ch: 'x',
            forward,
            till: true,
            again: true,
        };
        vec![Command::Move(motion, 1)]
    };
    assert_eq!(press(&mut keys, ";", VimMode::Normal), find(true));
    assert_eq!(press(&mut keys, ",", VimMode::Normal), find(false));
    assert!(normal(";").is_empty());
}
