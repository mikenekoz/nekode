use super::*;
use crate::kernel::services::ports::settings::{LspServerConfig, LspSettings};
use std::collections::BTreeMap;

#[test]
fn parses_global_lsp_override_trimming_whitespace() {
    let settings = Settings {
        lsp: LspSettings {
            command: Some("  rust-analyzer  ".to_string()),
            args: vec!["".to_string(), "  --foo  ".to_string(), "   ".to_string()],
            ..Default::default()
        },
        ..Default::default()
    };
    let parsed = parse_settings(settings);
    assert_eq!(
        parsed.lsp_launch.global,
        Some(("rust-analyzer".to_string(), vec!["--foo".to_string()]))
    );
}

#[test]
fn blank_global_lsp_command_yields_no_override() {
    let settings = Settings {
        lsp: LspSettings {
            command: Some("   ".to_string()),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(parse_settings(settings).lsp_launch.global, None);
}

#[test]
fn parses_per_server_override_by_kind_and_ignores_unknown() {
    let mut servers = BTreeMap::new();
    servers.insert(
        "gopls".to_string(),
        LspServerConfig {
            command: Some(" /bin/gopls ".to_string()),
            args: Some(vec!["-x".to_string(), "  ".to_string()]),
            initialization_options: None,
        },
    );
    servers.insert(
        "not-a-real-server".to_string(),
        LspServerConfig {
            command: Some("nope".to_string()),
            ..Default::default()
        },
    );
    let settings = Settings {
        lsp: LspSettings {
            servers,
            ..Default::default()
        },
        ..Default::default()
    };

    let parsed = parse_settings(settings);
    let gopls = parsed
        .lsp_launch
        .servers
        .get(&LspServerKind::Gopls)
        .expect("gopls override present");
    assert_eq!(gopls.command.as_deref(), Some("/bin/gopls"));
    assert_eq!(gopls.args.as_deref(), Some(&["-x".to_string()][..]));
    // Unknown server keys are dropped, so only gopls remains.
    assert_eq!(parsed.lsp_launch.servers.len(), 1);
}

#[test]
fn key_names_are_understood() {
    use crate::core::event::{Key, KeyCode, KeyModifiers};
    let control_shift = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
    for (name, key) in [
        ("ctrl+f", Some(Key::ctrl(KeyCode::Char('f')))),
        (
            "Ctrl + Shift + F",
            Some(Key::new(KeyCode::Char('f'), control_shift).normalized()),
        ),
        ("F12", Some(Key::new(KeyCode::F(12), KeyModifiers::NONE))),
        ("ctrl+space", Some(Key::ctrl(KeyCode::Char(' ')))),
        ("fn", None),
        ("ctrl", None),
        ("", None),
    ] {
        assert_eq!(parse_keybinding(name), key, "{name}");
    }
}
