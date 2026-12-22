use super::*;
use crate::models::LoadState;
use slotmap::Key;

fn style_of(name: &str, is_dir: bool, is_selected: bool, is_open: bool) -> Style {
    let row = FileTreeRow {
        id: NodeId::null(),
        depth: 0,
        name: name.into(),
        is_dir,
        is_expanded: false,
        load_state: LoadState::Loaded,
    };
    row_style(&row, is_selected, is_open, &Theme::default())
}

#[test]
fn only_the_selected_and_the_open_file_stand_out() {
    let theme = Theme::default();
    let open = style_of("main.rs", false, false, true);
    assert_eq!(open.fg, Some(theme.header_fg));
    assert!(open.mods.contains(Mod::BOLD));

    let selected = style_of("main.rs", false, true, true);
    assert_eq!(selected.bg, Some(theme.palette_selected_bg));
    assert_eq!(selected.fg, Some(theme.palette_selected_fg));

    assert_eq!(
        style_of("src", true, false, false),
        style_of("a.rs", false, false, false)
    );
    assert_eq!(
        style_of("src", true, false, false).fg,
        Some(theme.palette_fg)
    );
    assert_eq!(
        style_of(".venv", true, false, false).fg,
        Some(theme.palette_muted_fg)
    );
}
