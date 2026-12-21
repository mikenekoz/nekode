use super::goto_byte_offset;
use crate::core::Command;
use crate::kernel::editor::action::EditorAction;
use crate::kernel::editor::EditorState;
use crate::kernel::editor::EditorTabState;
use crate::kernel::editor::TabId;
use crate::kernel::editor::{DiskState, ReloadCause, ReloadRequest};
use crate::kernel::services::ports::EditorConfig;
use crate::kernel::Effect;
use ropey::Rope;
use std::path::PathBuf;

type ComputeSyntaxEffect = (
    TabId,
    u64,
    crate::kernel::language::LanguageId,
    Rope,
    tree_sitter::Tree,
    Vec<(usize, usize)>,
);

fn first_compute_syntax_effect(effects: &[Effect]) -> Option<ComputeSyntaxEffect> {
    effects.iter().find_map(|effect| match effect {
        Effect::ComputeSyntaxHighlights {
            tab_id,
            version,
            language,
            rope,
            tree,
            segments,
        } => Some((
            *tab_id,
            *version,
            *language,
            rope.clone(),
            tree.clone(),
            segments.clone(),
        )),
        _ => None,
    })
}

fn has_compute_syntax_effect(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::ComputeSyntaxHighlights { .. }))
}

#[test]
fn test_goto_byte_offset_eof_multibyte() {
    let config = EditorConfig::default();
    let mut tab = EditorTabState::from_file(TabId::new(1), "Untitled".into(), "", &config);
    tab.buffer.set_rope(Rope::from_str("é"));

    let byte_offset = tab.buffer.rope().len_bytes();
    goto_byte_offset(&mut tab, byte_offset, config.tab_size);

    assert_eq!(tab.buffer.cursor(), (0, 1));
}

/// 打开 `test.txt` 并输入一个字符，返回此刻的 HEAD，也就是保存会写到磁盘上的内容。
fn editor_with_an_edit() -> (EditorState, crate::models::OpId) {
    let mut editor = EditorState::new(EditorConfig::default());
    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: PathBuf::from("test.txt"),
        content: "hello".to_string(),
    });
    let _ = editor.apply_command(0, Command::InsertChar('x'));
    let head = editor.pane(0).unwrap().active_tab().unwrap().history.head();
    (editor, head)
}

fn is_dirty_after_saving(editor: &mut EditorState, head: crate::models::OpId) -> bool {
    let _ = editor.dispatch_action(EditorAction::Saved {
        pane: 0,
        path: PathBuf::from("test.txt"),
        success: true,
        head,
    });
    editor.pane(0).unwrap().active_tab().unwrap().dirty
}

#[test]
fn edits_made_while_saving_stay_unsaved() {
    let (mut editor, written) = editor_with_an_edit();
    let _ = editor.apply_command(0, Command::InsertChar('y'));
    assert!(is_dirty_after_saving(&mut editor, written));
    let latest = editor.pane(0).unwrap().active_tab().unwrap().history.head();
    assert!(!is_dirty_after_saving(&mut editor, latest));
}

/// 撤销再重做只让版本号变大，内容没有变。
#[test]
fn returning_to_the_written_content_while_saving_counts_as_saved() {
    let (mut editor, written) = editor_with_an_edit();
    let _ = editor.apply_command(0, Command::Undo);
    let _ = editor.apply_command(0, Command::Redo);
    assert!(!is_dirty_after_saving(&mut editor, written));
}

#[test]
fn test_apply_text_edit_swaps_and_clamps_byte_ranges() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("test.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "hello".to_string(),
    });

    let (changed, _) = editor.dispatch_action(EditorAction::ApplyTextEditToTab {
        pane: 0,
        tab_index: 0,
        start_byte: 999,
        end_byte: 0,
        text: "x".to_string(),
    });
    assert!(changed);
    assert_eq!(
        editor.pane(0).unwrap().active_tab().unwrap().buffer.text(),
        "x"
    );
}

#[test]
fn test_apply_text_edit_noop_on_empty_edit() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("test.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "hello".to_string(),
    });

    let (changed, effects) = editor.dispatch_action(EditorAction::ApplyTextEditToTab {
        pane: 0,
        tab_index: 0,
        start_byte: 2,
        end_byte: 2,
        text: String::new(),
    });
    assert!(!changed);
    assert!(effects.is_empty());
    assert_eq!(
        editor.pane(0).unwrap().active_tab().unwrap().buffer.text(),
        "hello"
    );
}

#[test]
fn test_apply_text_edit_inserts_at_eof_multibyte() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("test.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "é".to_string(),
    });

    let (changed, _) = editor.dispatch_action(EditorAction::ApplyTextEditToTab {
        pane: 0,
        tab_index: 0,
        start_byte: 100,
        end_byte: 100,
        text: "x".to_string(),
    });
    assert!(changed);
    assert_eq!(
        editor.pane(0).unwrap().active_tab().unwrap().buffer.text(),
        "éx"
    );
}

#[test]
fn test_reload_cause_manual_overwrites_dirty_but_external_sync_does_not() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("test.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "base".to_string(),
    });

    let (changed, _) = editor.apply_command(0, Command::InsertChar('x'));
    assert!(changed);

    let before = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists")
        .buffer
        .text();

    let (changed, effects) = editor.dispatch_action(EditorAction::FileReloaded {
        content: "disk-external".to_string(),
        request: ReloadRequest {
            pane: 0,
            path: path.clone(),
            cause: ReloadCause::ExternalSync,
            request_id: 1,
        },
    });
    assert!(!changed);
    assert!(effects.is_empty());

    let tab_after_external = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists");
    assert!(tab_after_external.dirty);
    assert_eq!(tab_after_external.buffer.text(), before);

    let (changed, effects) = editor.dispatch_action(EditorAction::FileReloaded {
        content: "disk-manual".to_string(),
        request: ReloadRequest {
            pane: 0,
            path,
            cause: ReloadCause::ManualCommand,
            request_id: 2,
        },
    });
    assert!(changed);
    assert!(effects.is_empty());

    let tab_after_manual = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists");
    assert!(!tab_after_manual.dirty);
    assert_eq!(tab_after_manual.buffer.text(), "disk-manual");
}

#[test]
fn test_file_reloaded_same_request_id_is_idempotent() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("test.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "base".to_string(),
    });

    let (changed, effects) = editor.dispatch_action(EditorAction::FileReloaded {
        content: "disk-v1".to_string(),
        request: ReloadRequest {
            pane: 0,
            path: path.clone(),
            cause: ReloadCause::ExternalSync,
            request_id: 1,
        },
    });
    assert!(changed);
    assert!(effects.is_empty());

    let after_first = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists");
    let version_after_first = after_first.edit_version;
    assert_eq!(after_first.buffer.text(), "disk-v1");

    let (changed, effects) = editor.dispatch_action(EditorAction::FileReloaded {
        content: "disk-v2-should-be-ignored".to_string(),
        request: ReloadRequest {
            pane: 0,
            path,
            cause: ReloadCause::ExternalSync,
            request_id: 1,
        },
    });
    assert!(!changed);
    assert!(effects.is_empty());

    let after_second = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists");
    assert_eq!(after_second.buffer.text(), "disk-v1");
    assert_eq!(after_second.edit_version, version_after_first);
}

#[test]
fn test_file_reloaded_lower_request_id_is_ignored() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("test.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path.clone(),
        content: "base".to_string(),
    });

    let (changed, _) = editor.dispatch_action(EditorAction::FileReloaded {
        content: "disk-newer".to_string(),
        request: ReloadRequest {
            pane: 0,
            path: path.clone(),
            cause: ReloadCause::ExternalSync,
            request_id: 2,
        },
    });
    assert!(changed);

    let after_newer = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists");
    let version_after_newer = after_newer.edit_version;
    assert_eq!(after_newer.buffer.text(), "disk-newer");

    let (changed, effects) = editor.dispatch_action(EditorAction::FileReloaded {
        content: "disk-older-ignored".to_string(),
        request: ReloadRequest {
            pane: 0,
            path,
            cause: ReloadCause::ExternalSync,
            request_id: 1,
        },
    });
    assert!(!changed);
    assert!(effects.is_empty());

    let after_older = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("tab exists");
    assert_eq!(after_older.buffer.text(), "disk-newer");
    assert_eq!(after_older.edit_version, version_after_newer);
}

#[test]
fn test_syntax_highlight_stale_inflight_immediately_requests_latest_version() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("main.rs");

    let (_, open_effects) = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "u\n".to_string(),
    });
    let (tab_id, stale_version, stale_language, stale_rope, stale_tree, stale_segments) =
        first_compute_syntax_effect(&open_effects).expect("open should schedule syntax highlight");

    let (changed, edit_effects) = editor.apply_command(0, Command::InsertChar('s'));
    assert!(changed);
    let (_, latest_version, latest_language, latest_rope, latest_tree, latest_segments) =
        first_compute_syntax_effect(&edit_effects)
            .expect("edit should schedule latest syntax highlight even when stale inflight exists");

    let current_version = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab")
        .edit_version;
    assert_eq!(latest_version, current_version);

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.syntax_highlight_inflight_version, Some(current_version));
    assert_eq!(tab.syntax_highlight_pending_version, None);

    let stale_patches = crate::kernel::editor::compute_highlight_patches(
        stale_language,
        &stale_tree,
        &stale_rope,
        &stale_segments,
    );
    let (changed, stale_reply_effects) =
        editor.dispatch_action(EditorAction::ApplySyntaxHighlightPatches {
            tab_id,
            version: stale_version,
            patches: stale_patches,
        });
    assert!(
        !changed,
        "stale reply should be ignored once latest request is already inflight"
    );
    assert!(
        !has_compute_syntax_effect(&stale_reply_effects),
        "stale reply should not enqueue extra work for current version"
    );

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.syntax_highlight_inflight_version, Some(current_version));
    assert_eq!(tab.syntax_highlight_pending_version, None);

    let latest_patches = crate::kernel::editor::compute_highlight_patches(
        latest_language,
        &latest_tree,
        &latest_rope,
        &latest_segments,
    );
    let (changed, latest_reply_effects) =
        editor.dispatch_action(EditorAction::ApplySyntaxHighlightPatches {
            tab_id,
            version: latest_version,
            patches: latest_patches,
        });
    assert!(changed);
    assert!(latest_reply_effects.is_empty());

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.syntax_highlight_inflight_version, None);
}

#[test]
fn test_syntax_highlight_inflight_without_reply_still_requests_latest_version() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("main.rs");

    let (_, open_effects) = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content: "u\n".to_string(),
    });
    let (_, inflight_version, _, _, _, _) =
        first_compute_syntax_effect(&open_effects).expect("open should schedule syntax highlight");

    let (changed, effects_v1) = editor.apply_command(0, Command::InsertChar('s'));
    assert!(changed);
    let (_, requested_v1, _, _, _, _) = first_compute_syntax_effect(&effects_v1)
        .expect("first edit should schedule latest syntax highlight");
    let version_v1 = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab")
        .edit_version;
    assert_eq!(requested_v1, version_v1);

    let (changed, effects_v2) = editor.apply_command(0, Command::InsertChar('e'));
    assert!(changed);
    let (_, requested_v2, _, _, _, _) = first_compute_syntax_effect(&effects_v2)
        .expect("second edit should schedule a newer syntax highlight request");
    let version_v2 = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab")
        .edit_version;
    assert!(version_v2 > version_v1);
    assert!(requested_v2 > requested_v1);
    assert!(requested_v1 > inflight_version);

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.syntax_highlight_inflight_version, Some(version_v2));
    assert_eq!(tab.syntax_highlight_pending_version, None);
}

#[test]
fn test_syntax_highlight_same_version_reschedules_until_dirty_lines_are_cleared() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("main.rs");
    let content = (0..600)
        .map(|idx| format!("fn item_{idx}() {{}}\n"))
        .collect::<String>();

    let (_, open_effects) = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content,
    });
    let (tab_id, version, language, rope, tree, segments) =
        first_compute_syntax_effect(&open_effects).expect("open should schedule syntax highlight");

    assert_eq!(segments.len(), 1, "expected a single budgeted syntax chunk");
    assert!(
        segments[0].1.saturating_sub(segments[0].0) <= 400,
        "syntax request should respect the per-request line budget"
    );

    let patches =
        crate::kernel::editor::compute_highlight_patches(language, &tree, &rope, &segments);
    let (changed, reply_effects) =
        editor.dispatch_action(EditorAction::ApplySyntaxHighlightPatches {
            tab_id,
            version,
            patches,
        });
    assert!(changed, "first syntax patch should be applied");
    let (_, reply_version, reply_language, reply_rope, reply_tree, reply_segments) =
        first_compute_syntax_effect(&reply_effects)
            .expect("remaining dirty lines should trigger a same-version follow-up request");
    assert_eq!(reply_version, version);
    assert_eq!(reply_segments.len(), 1);
    assert_eq!(reply_segments[0].0, segments[0].1);
    assert!(
        reply_segments[0].1 > reply_segments[0].0,
        "follow-up request should cover the remaining dirty lines"
    );

    let reply_patches = crate::kernel::editor::compute_highlight_patches(
        reply_language,
        &reply_tree,
        &reply_rope,
        &reply_segments,
    );
    let (changed, final_effects) =
        editor.dispatch_action(EditorAction::ApplySyntaxHighlightPatches {
            tab_id,
            version,
            patches: reply_patches,
        });
    assert!(changed, "follow-up syntax patch should be applied");
    assert!(
        !has_compute_syntax_effect(&final_effects),
        "once all dirty lines are cleared there should be no more follow-up work"
    );

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    let remaining_dirty = tab
        .syntax_highlight_cache
        .as_ref()
        .expect("syntax cache")
        .dirty_segments();
    assert!(
        remaining_dirty.is_empty(),
        "all dirty syntax lines should be cleared after the follow-up chunk is applied"
    );
}

#[test]
fn external_change_reloads_a_clean_tab_but_marks_a_dirty_one_as_conflict() {
    for dirty in [false, true] {
        let mut editor = EditorState::new(EditorConfig::default());
        let path = PathBuf::from("shared.txt");
        let _ = editor.dispatch_action(EditorAction::OpenFile {
            pane: 0,
            path: path.clone(),
            content: "text".to_string(),
        });
        if dirty {
            let _ = editor.apply_command(0, Command::InsertChar('x'));
        }

        let (_, effects) =
            editor.dispatch_action(EditorAction::FileExternallyModified { path: path.clone() });

        let disk_state = &editor.pane(0).unwrap().active_tab().unwrap().disk_state;
        if dirty {
            assert!(effects.is_empty());
            assert!(matches!(disk_state, DiskState::ConflictExternalModified));
        } else {
            let [Effect::ReloadFile(request)] = effects.as_slice() else {
                panic!("expected one ReloadFile effect, got {effects:?}");
            };
            assert_eq!(request.path, path);
            assert_eq!(request.cause, ReloadCause::ExternalSync);
            assert!(matches!(disk_state, DiskState::InSync));
        }
    }
}

#[test]
#[cfg(unix)]
fn test_file_externally_modified_with_path_representation_mismatch_is_supported() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let real_path = dir.path().join("real.txt");
    std::fs::write(&real_path, "seed").expect("write seed");
    let symlink_path = dir.path().join("real-link.txt");
    std::os::unix::fs::symlink(&real_path, &symlink_path).expect("create symlink");

    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: symlink_path,
        content: "seed".to_string(),
    });

    let canonical_path = real_path.canonicalize().expect("canonicalize");
    let (changed, effects) = editor.dispatch_action(EditorAction::FileExternallyModified {
        path: canonical_path,
    });

    assert!(
        changed,
        "canonical and symlink forms should be treated as same file"
    );
    let request = match effects.as_slice() {
        [Effect::ReloadFile(request)] => request,
        other => panic!("expected one ReloadFile effect, got {other:?}"),
    };
    assert_eq!(request.pane, 0);

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert!(matches!(tab.disk_state, DiskState::InSync));
}

#[test]
fn test_close_tabs_by_id_removes_requested_tabs() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);

    let path_a = PathBuf::from("a.txt");
    let path_b = PathBuf::from("b.txt");
    let path_c = PathBuf::from("c.txt");

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path_a,
        content: "a".to_string(),
    });
    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path_b,
        content: "b".to_string(),
    });
    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path: path_c,
        content: "c".to_string(),
    });

    let pane = editor.pane(0).expect("pane exists");
    assert_eq!(pane.tabs.len(), 3);
    let close_ids = vec![pane.tabs[0].id, pane.tabs[2].id];

    let (changed, effects) = editor.dispatch_action(EditorAction::CloseTabs {
        pane: 0,
        tab_ids: close_ids,
    });

    assert!(changed);
    assert!(effects.is_empty());

    let pane = editor.pane(0).expect("pane exists");
    assert_eq!(pane.tabs.len(), 1);
    assert_eq!(pane.tabs[0].title, "b.txt");
}

#[test]
fn test_scroll_horizontal_updates_offset_and_disables_follow_cursor() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("wide.txt");
    let content = format!("{}\n", "x".repeat(200));

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content,
    });
    let _ = editor.dispatch_action(EditorAction::SetViewportSize {
        pane: 0,
        width: 20,
        height: 5,
    });

    let (changed, effects) = editor.dispatch_action(EditorAction::ScrollHorizontal {
        pane: 0,
        delta_columns: 12,
    });
    assert!(changed);
    assert!(effects.is_empty());

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.viewport.horiz_offset, 12);
    assert!(!tab.viewport.follow_cursor);
}

#[test]
fn test_scroll_horizontal_clamps_to_zero_and_visible_max_width() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("wide.txt");
    let content = format!("{}\n", "x".repeat(200));

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content,
    });
    let _ = editor.dispatch_action(EditorAction::SetViewportSize {
        pane: 0,
        width: 20,
        height: 5,
    });

    let _ = editor.dispatch_action(EditorAction::ScrollHorizontal {
        pane: 0,
        delta_columns: 10_000,
    });
    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.viewport.horiz_offset, 180);

    let _ = editor.dispatch_action(EditorAction::ScrollHorizontal {
        pane: 0,
        delta_columns: -10_000,
    });
    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(tab.viewport.horiz_offset, 0);
}

#[test]
fn test_scroll_vertical_allows_scrolling_beyond_last_visible_line() {
    let config = EditorConfig::default();
    let mut editor = EditorState::new(config);
    let path = PathBuf::from("many.txt");
    let content = (0..100).map(|i| format!("line {i}\n")).collect::<String>();

    let _ = editor.dispatch_action(EditorAction::OpenFile {
        pane: 0,
        path,
        content,
    });
    let _ = editor.dispatch_action(EditorAction::SetViewportSize {
        pane: 0,
        width: 80,
        height: 30,
    });

    let (changed, effects) = editor.dispatch_action(EditorAction::Scroll {
        pane: 0,
        delta_lines: 10_000,
    });
    assert!(changed);
    assert!(effects.is_empty());

    let tab = editor
        .pane(0)
        .and_then(|pane| pane.active_tab())
        .expect("active tab");
    assert_eq!(
        tab.viewport.line_offset,
        tab.buffer.len_lines().saturating_sub(1)
    );
    assert!(!tab.viewport.follow_cursor);
}
