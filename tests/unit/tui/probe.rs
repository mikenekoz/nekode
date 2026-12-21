use super::*;

const GHOSTTY: &[u8] =
    b"\x1b[?0u\x1bP>|ghostty 1.3.1\x1b\\\x1bP1$r0;48:2::17:34:51m\x1b\\\x1b[?62;22;52c";

#[test]
fn reads_every_reply_from_ghostty() {
    let caps = parse_replies(GHOSTTY);
    assert_eq!(
        caps,
        TerminalCapabilities {
            name: Some("ghostty 1.3.1".to_string()),
            kitty_keyboard: true,
            true_color: true,
            complete: true,
        }
    );
}

#[test]
fn replies_split_at_any_byte_are_never_misread() {
    for cut in 0..GHOSTTY.len() {
        assert!(!parse_replies(&GHOSTTY[..cut]).complete, "cut at {cut}");
    }
}

#[test]
fn typed_keys_and_mouse_reports_between_replies_are_skipped() {
    let mut bytes = b"abc\x1b[<35;10;5M\x1b[I\x1bx".to_vec();
    bytes.extend_from_slice(GHOSTTY);
    assert_eq!(parse_replies(&bytes), parse_replies(GHOSTTY));
}

#[test]
fn da1_alone_means_no_extra_capabilities() {
    let caps = parse_replies(b"\x1b[?1;2c");
    assert!(caps.complete);
    assert!(!caps.kitty_keyboard);
    assert!(!caps.true_color);
    assert_eq!(caps.name, None);
}

#[test]
fn true_color_needs_the_exact_color_back() {
    assert!(echoes_probe_color("48;2;17;34;51m"));
    assert!(echoes_probe_color("0;48:2:17:34:51m"));
    assert!(!echoes_probe_color("0;48:5:235m"));
    assert!(!echoes_probe_color("0m"));
}

#[test]
fn tmux_counts_as_true_color_but_not_as_kitty_keyboard() {
    let caps = parse_replies(b"\x1bP>|tmux 3.8a\x1b\\\x1b[?1;2;4c");
    assert!(caps.true_color);
    assert!(!caps.kitty_keyboard);
}

#[test]
fn keyboard_protocol_only_uses_encodings_we_can_parse() {
    let kitty = TerminalCapabilities {
        kitty_keyboard: true,
        ..Default::default()
    };
    let plain = TerminalCapabilities::default();
    let format = |value: &'static str| move || Some(value.to_string());

    assert_eq!(
        keyboard_protocol_for(&kitty, || None),
        KeyboardProtocol::Kitty
    );
    assert_eq!(
        keyboard_protocol_for(&plain, format("csi-u\n")),
        KeyboardProtocol::ModifyOtherKeys
    );
    assert_eq!(
        keyboard_protocol_for(&plain, format("xterm\n")),
        KeyboardProtocol::Legacy
    );
    assert_eq!(
        keyboard_protocol_for(&plain, || None),
        KeyboardProtocol::Legacy
    );
}
