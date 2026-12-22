use super::*;
use crate::core::edit::Motion;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::lsp::char_at_position;
use crate::kernel::services::ports::EditorConfig;

fn millis(value: u64) -> Option<Duration> {
    Some(Duration::from_millis(value))
}

#[test]
fn boundary_characters_refresh_at_once_unless_disabled() {
    let mut timing = LspInputTimingConfig {
        boundary_chars: ".".to_string(),
        boundary_immediate: true,
        ..Default::default()
    };
    let at_once = RefreshDelays {
        inlay_hints: millis(0),
        folding_range: millis(0),
    };
    let after_typing = RefreshDelays {
        inlay_hints: millis(timing.identifier_debounce_ms.inlay_hints),
        folding_range: millis(timing.identifier_debounce_ms.folding_range),
    };

    assert_eq!(
        refresh_delays(&Command::InsertChar('.'), true, &timing),
        at_once
    );
    assert_eq!(
        refresh_delays(&Command::InsertChar('a'), true, &timing),
        after_typing
    );
    timing.boundary_immediate = false;
    assert_eq!(
        refresh_delays(&Command::InsertChar('.'), true, &timing),
        after_typing
    );
}

#[test]
fn scrolling_only_refreshes_inlay_hints() {
    let timing = LspInputTimingConfig::default();
    let delays = refresh_delays(&Command::Move(Motion::PageDown, 1), false, &timing);
    assert!(delays.inlay_hints.is_some());
    assert_eq!(delays.folding_range, None);
    assert_eq!(
        refresh_delays(&Command::Save, false, &timing),
        RefreshDelays::default()
    );
}

/// 服务器依次应用增量之后，手里的内容应该和编辑器一样。
#[test]
fn the_changes_bring_the_server_to_the_same_text() {
    let config = EditorConfig::default();
    let mut tab = EditorTabState::from_file(TabId::new(1), "a.txt".into(), "😀a\r\n😀b\n", &config);
    let mut server = tab.buffer.rope().clone();
    tab.buffer.set_cursor(0, 1);
    let commands = [
        Command::AddCursorBelow,
        Command::InsertChar('中'),
        Command::InsertNewline,
        Command::DELETE_BACKWARD,
        Command::Undo,
        Command::Undo,
        Command::Redo,
        Command::DELETE_LINE,
        Command::Undo,
    ];
    for command in commands {
        let version = tab.edit_version;
        tab.apply_command(command.clone(), 0, &config);
        if tab.edit_version == version {
            continue;
        }
        let encoding = LspPositionEncoding::Utf16;
        for change in last_changes(&tab, encoding) {
            let range = change.range.unwrap();
            let start = char_at_position(&server, range.start, encoding);
            server.remove(start..char_at_position(&server, range.end, encoding));
            server.insert(start, &change.text);
        }
        assert_eq!(&server, tab.buffer.rope(), "{command:?}");
    }

    tab.reload_from_content("new", &config);
    assert!(last_changes(&tab, LspPositionEncoding::Utf16).is_empty());
}

#[test]
fn position_after_counts_lines_and_encoding_units() {
    let start = LspPosition {
        line: 2,
        character: 4,
    };
    let after = |text| position_after(start, text, LspPositionEncoding::Utf16);
    assert_eq!(after("a😀").character, 7);
    assert_eq!(
        after("x\r\nab"),
        LspPosition {
            line: 3,
            character: 2
        }
    );
}
