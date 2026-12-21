use super::*;

#[test]
fn editor_has_cursor_bindings() {
    let service = KeybindingService::new();
    assert_eq!(
        service.resolve(KeybindingContext::Editor, &Key::simple(KeyCode::Left)),
        Some(&Command::CursorLeft)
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
        Some(Command::DeleteBackward)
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
