use super::*;

const GHOSTTY: &[u8] =
    b"\x1b[?0u\x1bP>|ghostty 1.3.1\x1b\\\x1bP1$r0;48:2::17:34:51m\x1b\\\x1b]10;rgb:d5d5/c4c4/a1a1\x1b\\\x1b]11;rgb:2828/2c2c/3434\x1b\\\x1b]4;1;rgb:fbfb/4949/3434\x1b\\\x1b_Gi=31;OK\x1b\\\x1b[?62;22;52c";

#[test]
fn reads_every_reply_from_ghostty() {
    let caps = parse_replies(GHOSTTY);
    let mut ansi = [None; 16];
    ansi[1] = Some((0xfb, 0x49, 0x34));
    assert_eq!(
        caps,
        TerminalCapabilities {
            name: Some("ghostty 1.3.1".to_string()),
            kitty_keyboard: true,
            true_color: true,
            styled_underline: true,
            native_progress: true,
            kitty_images: true,
            palette: TerminalPalette {
                foreground: Some((0xd5, 0xc4, 0xa1)),
                background: Some((0x28, 0x2c, 0x34)),
                ansi,
            },
            complete: true,
        }
    );
}

#[test]
fn background_color_accepts_every_reply_format() {
    let background = |reply: &[u8]| parse_replies(reply).palette.background;
    assert_eq!(
        background(b"\x1b]11;rgb:ff/80/00\x07\x1b[?1c"),
        Some((255, 128, 0))
    );
    assert_eq!(
        background(b"\x1b]11;rgba:ffff/0000/8080/ffff\x1b\\"),
        Some((255, 0, 128))
    );
    assert_eq!(background(b"\x1b]11;rgb:f/0/0\x07"), Some((255, 0, 0)));
    // 别的 OSC、残缺或看不懂的值都当没回答。
    assert_eq!(background(b"\x1b]10;rgb:ff/ff/ff\x07"), None);
    assert_eq!(background(b"\x1b]11;rgb:ff/ff\x07"), None);
    assert_eq!(background(b"\x1b]11;white\x07"), None);
}

#[test]
fn unexpected_palette_replies_are_ignored() {
    for reply in [
        "4;16;rgb:ff/ff/ff",
        "4;x;rgb:ff/ff/ff",
        "4;1",
        "4;1;red",
        "52;c;aGk=",
    ] {
        let caps = parse_replies(format!("\x1b]{reply}\x07\x1b[?1c").as_bytes());
        assert!(caps.complete, "{reply}");
        assert_eq!(caps.palette, TerminalPalette::default(), "{reply}");
    }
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
fn keyboard_protocol_follows_what_the_terminal_and_tmux_support() {
    let kitty = TerminalCapabilities {
        kitty_keyboard: true,
        ..Default::default()
    };
    let plain = TerminalCapabilities::default();
    let on = TmuxStatus::parse("1|on|on||ghostty 1.3.1").unwrap();
    let off = TmuxStatus::parse("1|on|off||ghostty 1.3.1").unwrap();
    let protocol = select_keyboard_protocol;
    assert_eq!(protocol(&kitty, None), KeyboardProtocol::Kitty);
    assert_eq!(
        protocol(&plain, Some(&on)),
        KeyboardProtocol::ModifyOtherKeys
    );
    assert_eq!(protocol(&plain, Some(&off)), KeyboardProtocol::Legacy);
    assert_eq!(protocol(&plain, None), KeyboardProtocol::Legacy);
}

#[test]
fn only_terminals_that_will_answer_are_asked_past_tmux() {
    let can_ask = |answer| can_ask_outer_terminal(&TmuxStatus::parse(answer).unwrap());
    assert!(can_ask("1|on|on||ghostty 1.3.1"));
    assert!(!can_ask("1|off|on||ghostty 1.3.1"));
    assert!(!can_ask("1|on|on||tmux 3.4"));
    assert!(!can_ask("1|on|on||"));
}

#[test]
fn native_progress_needs_a_recent_ghostty() {
    for (name, expected) in [
        ("ghostty 1.3.1", true),
        ("ghostty 1.2.0-main+abc", true),
        ("ghostty 1.1.3", false),
        ("tmux 3.5a", false),
        ("iTerm2 3.5.0", false),
    ] {
        assert_eq!(shows_native_progress(name), expected, "{name}");
    }
}

#[test]
fn images_need_a_terminal_that_draws_them_from_placeholders() {
    let caps = |name: &str, kitty_images| TerminalCapabilities {
        name: Some(name.to_string()),
        kitty_images,
        ..Default::default()
    };
    let transport = |name, kitty_images, tmux: Option<&str>| {
        let tmux = tmux.map(|answer| TmuxStatus::parse(answer).unwrap());
        select_image_transport(&caps(name, kitty_images), tmux.as_ref())
    };
    let direct = Some(ImageTransport::Direct);
    let through_tmux = Some(ImageTransport::TmuxPassthrough);
    assert_eq!(transport("ghostty 1.3.1", true, None), direct);
    assert_eq!(transport("kitty(0.42.0)", true, None), direct);
    assert_eq!(transport("ghostty 1.3.1", false, None), None);
    assert_eq!(transport("WezTerm 20240203", true, None), None);

    assert_eq!(
        transport("tmux 3.6a", false, Some("1|on|||ghostty 1.3.1\n")),
        through_tmux
    );
    assert_eq!(
        transport("tmux 3.6a", false, Some("1|all|||kitty(0.42.0)")),
        through_tmux
    );
    assert_eq!(
        transport("tmux 3.6a", false, Some("1|off|||ghostty 1.3.1")),
        None
    );
    assert_eq!(
        transport("tmux 3.6a", false, Some("1|on|||iTerm2 3.5")),
        None
    );
    assert_eq!(transport("tmux 3.6a", false, None), None);
}
