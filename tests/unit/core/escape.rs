use super::*;

#[test]
fn base64_pads_to_whole_groups() {
    let cases = [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
    ];
    for (input, expected) in cases {
        assert_eq!(base64(input.as_bytes()), expected);
    }
    assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
}

#[test]
fn passthrough_doubles_every_escape_inside() {
    assert_eq!(
        tmux_passthrough("\x1b_Ga=q\x1b\\"),
        "\x1bPtmux;\x1b\x1b_Ga=q\x1b\x1b\\\x1b\\"
    );
}
