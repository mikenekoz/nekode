use super::*;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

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

    assert_eq!(refresh_delays(&Command::InsertChar('.'), &timing), at_once);
    assert_eq!(
        refresh_delays(&Command::InsertChar('a'), &timing),
        after_typing
    );
    timing.boundary_immediate = false;
    assert_eq!(
        refresh_delays(&Command::InsertChar('.'), &timing),
        after_typing
    );
}

#[test]
fn scrolling_only_refreshes_inlay_hints() {
    let timing = LspInputTimingConfig::default();
    let delays = refresh_delays(&Command::PageDown, &timing);
    assert!(delays.inlay_hints.is_some());
    assert_eq!(delays.folding_range, None);
    assert_eq!(
        refresh_delays(&Command::Save, &timing),
        RefreshDelays::default()
    );
}

#[test]
fn last_change_describes_the_most_recent_edit() {
    let config = EditorConfig::default();
    let mut tab =
        EditorTabState::from_file(TabId::new(1), PathBuf::from("test.rs"), "a\n", &config);
    let at = |line, character| LspPosition { line, character };
    tab.buffer.set_cursor(1, 0);

    tab.apply_command(Command::InsertChar('中'), 0, &config);
    let change = last_change(&tab, LspPositionEncoding::Utf16).expect("insert is incremental");
    assert_eq!(change.text, "中");
    assert_eq!(
        change.range,
        Some(LspRange {
            start: at(1, 0),
            end: at(1, 0)
        })
    );

    tab.apply_command(Command::DeleteBackward, 0, &config);
    let change = last_change(&tab, LspPositionEncoding::Utf8).expect("delete is incremental");
    assert_eq!(change.text, "");
    assert_eq!(
        change.range,
        Some(LspRange {
            start: at(1, 0),
            end: at(1, 3)
        })
    );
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
