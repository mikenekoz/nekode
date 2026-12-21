use super::*;

#[test]
fn shift_tab_has_one_spelling_per_combination() {
    let key = |code, modifiers| Key::new(code, modifiers).normalized();
    let shift = KeyModifiers::SHIFT;
    let ctrl_shift = KeyModifiers::CONTROL | KeyModifiers::SHIFT;

    // crossterm 上报 Shift+Tab 时带着 SHIFT。
    assert_eq!(key(KeyCode::BackTab, shift), Key::simple(KeyCode::BackTab));
    assert_eq!(key(KeyCode::Tab, shift), Key::simple(KeyCode::BackTab));
    assert_eq!(
        key(KeyCode::BackTab, ctrl_shift),
        Key::ctrl_shift(KeyCode::Tab)
    );
    assert_eq!(
        key(KeyCode::Tab, KeyModifiers::CONTROL),
        Key::ctrl(KeyCode::Tab)
    );
}
