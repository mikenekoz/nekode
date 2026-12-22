use super::*;
use crate::test_support::TestEnv;

/// 只留下给定的变量，其余与颜色有关的都去掉。
fn env_with(vars: &[(&'static str, &str)]) -> TestEnv {
    let mut env = TestEnv::lock();
    for name in ["NEKODE_COLOR_SUPPORT", "COLORTERM", "TERM"] {
        env.remove(name);
    }
    for (name, value) in vars {
        env.set(name, value);
    }
    env
}

#[test]
fn guesses_from_the_environment() {
    use TerminalColorSupport::{Ansi256, TrueColor};
    for (vars, expected) in [
        (
            vec![("COLORTERM", "truecolor"), ("TERM", "xterm")],
            TrueColor,
        ),
        (vec![("TERM", "xterm-256color")], Ansi256),
    ] {
        let _env = env_with(&vars);
        assert_eq!(detect_terminal_color_support(), expected, "{vars:?}");
    }
}

#[test]
fn explicit_override_takes_precedence() {
    let mut env = env_with(&[("COLORTERM", "truecolor"), ("TERM", "xterm-256color")]);
    for (value, expected) in [
        ("16", TerminalColorSupport::Ansi16),
        ("ansi256", TerminalColorSupport::Ansi256),
        ("truecolor", TerminalColorSupport::TrueColor),
    ] {
        env.set("NEKODE_COLOR_SUPPORT", value);
        assert_eq!(detect_terminal_color_support(), expected, "{value}");
    }
}

#[test]
fn terminal_answer_upgrades_env_guess_but_not_explicit_override() {
    let mut env = env_with(&[("TERM", "xterm-256color")]);
    assert_eq!(
        resolve_terminal_color_support(true),
        TerminalColorSupport::TrueColor
    );
    assert_eq!(
        resolve_terminal_color_support(false),
        TerminalColorSupport::Ansi256
    );

    env.set("NEKODE_COLOR_SUPPORT", "16");
    assert_eq!(
        resolve_terminal_color_support(true),
        TerminalColorSupport::Ansi16
    );
}
