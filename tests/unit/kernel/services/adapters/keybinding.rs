use super::*;
use crate::core::edit::Motion;

#[test]
fn editor_has_cursor_bindings() {
    let service = KeybindingService::new();
    assert_eq!(
        service.resolve(KeybindingContext::Editor, &Key::simple(KeyCode::Left)),
        Some(&Command::Move(Motion::Left, 1))
    );
}

#[test]
fn global_commands_fall_through_in_editor() {
    let service = KeybindingService::new();
    assert_eq!(
        service.resolve(KeybindingContext::Editor, &Key::ctrl(KeyCode::Char('b'))),
        Some(&Command::ToggleSidebar)
    );
}

#[test]
fn esc_resolves_to_escape_in_all_contexts() {
    let service = KeybindingService::new();
    let esc = Key::simple(KeyCode::Esc);
    assert_eq!(
        service.resolve(KeybindingContext::Editor, &esc),
        Some(&Command::Escape)
    );
    assert_eq!(
        service.resolve(KeybindingContext::CommandLine, &esc),
        Some(&Command::CommandLineClose)
    );
    assert_eq!(
        service.resolve(KeybindingContext::EditorSearchBar, &esc),
        Some(&Command::Escape)
    );
    assert_eq!(
        service.resolve(KeybindingContext::Overlay, &esc),
        Some(&Command::CloseOverlay)
    );
}

#[test]
fn searchbar_overrides_backspace() {
    let service = KeybindingService::new();
    assert_eq!(
        service.resolve(
            KeybindingContext::EditorSearchBar,
            &Key::simple(KeyCode::Backspace)
        ),
        Some(&Command::EditorSearchBarBackspace)
    );
}

#[test]
fn modified_enter_and_backspace_keep_their_legacy_meaning_when_unbound() {
    let service = KeybindingService::new();
    let resolve = |context, key: Key| service.resolve(context, &key).cloned();
    let editor = KeybindingContext::Editor;

    assert_eq!(
        resolve(editor, Key::shift(KeyCode::Enter)),
        Some(Command::InsertNewline)
    );
    assert_eq!(
        resolve(editor, Key::shift(KeyCode::Backspace)),
        Some(Command::DELETE_BACKWARD)
    );
    assert_eq!(
        resolve(editor, Key::ctrl(KeyCode::Char('['))),
        Some(Command::Escape)
    );
    // 显式绑定优先于等价键。
    assert_eq!(
        resolve(editor, Key::alt(KeyCode::Enter)),
        Some(Command::LspCodeAction)
    );
    assert_eq!(
        resolve(
            KeybindingContext::EditorSearchBar,
            Key::shift(KeyCode::Enter)
        ),
        Some(Command::FindPrev)
    );
}

#[test]
fn the_sidebar_has_a_key_that_tmux_does_not_take() {
    let service = KeybindingService::new();
    for key in [Key::ctrl(KeyCode::Char('b')), Key::simple(KeyCode::F(9))] {
        let command = service.resolve(KeybindingContext::Editor, &key);
        assert_eq!(command, Some(&Command::ToggleSidebar));
    }
    // 界面上提示的是在哪都能用的那个。
    let shown = service.key_for(&Command::ToggleSidebar);
    assert_eq!(shown, Some(Key::simple(KeyCode::F(9))));
}
