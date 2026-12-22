use super::*;
use crate::kernel::editor::{EditorPaneState, EditorTabState, SearchBarMode, Snippet, TabId};
use crate::kernel::services::ports::EditorConfig;
use crate::models::Selection;
use crate::ui::backend::test::TestBackend;
use crate::ui::backend::Backend;
use crate::ui::core::geom::Rect;
use crate::ui::core::painter::{PaintCmd, Painter};
use crate::ui::core::style::{Color, Mod};
use crate::ui::core::theme::Theme;
use std::path::PathBuf;

fn default_render_options(
    show_vertical_scrollbar: bool,
) -> crate::views::EditorPaneRenderOptions<'static> {
    crate::views::EditorPaneRenderOptions {
        show_vertical_scrollbar,
        ..Default::default()
    }
}

#[test]
fn paint_editor_pane_without_tabs_leaves_the_area_for_the_start_page() {
    let config = EditorConfig::default();
    let pane = EditorPaneState::new();
    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 10), &pane, &config);

    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        default_render_options(true),
        None,
    );

    assert!(!painter
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, PaintCmd::Text { .. })));
}

#[test]
fn paint_editor_pane_gutter_renders_full_two_digit_line_number() {
    // Regression: after the git gutter marker was removed, the number field shrank to one
    // reserved (fold) column. The digit-paint math must use `area.w - 1`, not `- 2`, or
    // multi-digit line numbers lose their last digit.
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let content = "x\n".repeat(12); // >= 10 lines => 2-digit line numbers
    let tab =
        EditorTabState::from_file(TabId::new(1), PathBuf::from("test.txt"), &content, &config);
    pane.tabs.push(tab);
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 20), &pane, &config);
    let theme = Theme::default();
    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    // Line 10 (1-indexed) renders on content row 9; its digits are right-aligned ending one
    // column left of the content (the last gutter column is reserved for the fold marker).
    let y = layout.content_area.y + 9;
    let last_digit_x = layout.content_area.x - 2;
    let first_digit_x = layout.content_area.x - 3;
    assert_eq!(buf.cell(first_digit_x, y).unwrap().symbol, "1");
    assert_eq!(buf.cell(last_digit_x, y).unwrap().symbol, "0");
}

#[test]
fn paint_editor_pane_search_bar_draws_find_label() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    pane.search_bar.show(SearchBarMode::Search);
    pane.search_bar.query.pattern = "abc".to_string();
    pane.search_bar.cursor_pos = pane.search_bar.query.pattern.len();

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 10), &pane, &config);

    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        default_render_options(true),
        None,
    );

    let texts: Vec<&str> = painter
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();

    assert!(texts.contains(&"Find: "));
    assert!(texts.iter().any(|t| t.contains("abc")));
}

#[test]
fn paint_editor_pane_search_bar_draws_nav_buttons() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    pane.search_bar.show(SearchBarMode::Search);

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 10), &pane, &config);

    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        default_render_options(true),
        None,
    );

    let texts: Vec<&str> = painter
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCmd::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();

    assert!(texts.contains(&" ▲ ▼ ✕"));
}

#[test]
fn paint_editor_pane_search_matches_use_match_and_current_match_backgrounds() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let tab = EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("test.txt"),
        "hello world hello\n",
        &config,
    );
    pane.tabs.push(tab);
    pane.active = 0;

    pane.search_bar.show(SearchBarMode::Search);
    pane.search_bar.query.pattern = "hello".to_string();
    let matcher = pane.search_bar.query.compile().unwrap();
    pane.search_bar.matches = matcher.find("hello world hello").collect();
    pane.search_bar.current_match_index = Some(1);

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let theme = Theme::default();
    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    let y = layout.content_area.y;
    let first_match_cell = buf.cell(layout.content_area.x + 1, y).unwrap();
    let current_match_cell = buf.cell(layout.content_area.x + 13, y).unwrap();

    assert_eq!(first_match_cell.style.bg, Some(theme.search_match_bg));
    assert_eq!(
        current_match_cell.style.bg,
        Some(theme.search_current_match_bg)
    );
}

#[test]
fn paint_editor_pane_transient_row_highlight_applies_destination_background() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    pane.tabs.push(EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("test.txt"),
        "alpha\nbeta\n",
        &config,
    ));
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let theme = Theme::default();
    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        crate::views::EditorPaneRenderOptions {
            transient_row_highlight: Some(crate::views::TransientRowHighlight { row: 0 }),
            ..default_render_options(true)
        },
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    let row0 = layout.content_area.y;
    let row1 = layout.content_area.y + 1;
    let highlighted = buf.cell(layout.content_area.x + 1, row0).unwrap();
    let untouched = buf.cell(layout.content_area.x + 1, row1).unwrap();

    assert_eq!(highlighted.style.bg, Some(theme.search_current_match_bg));
    assert_ne!(untouched.style.bg, Some(theme.search_current_match_bg));
}

#[test]
fn paint_editor_pane_selection_background_overrides_search_match_background() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let mut tab = EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("test.txt"),
        "hello world hello\n",
        &config,
    );
    let selection = Selection::between((0, 12), (0, 17));
    tab.buffer.set_selection(Some(selection));
    pane.tabs.push(tab);
    pane.active = 0;

    pane.search_bar.show(SearchBarMode::Search);
    pane.search_bar.query.pattern = "hello".to_string();
    let matcher = pane.search_bar.query.compile().unwrap();
    pane.search_bar.matches = matcher.find("hello world hello").collect();
    pane.search_bar.current_match_index = Some(1);

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let theme = Theme::default();
    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    let y = layout.content_area.y;
    let cell = buf.cell(layout.content_area.x + 13, y).unwrap();
    assert_eq!(cell.style.bg, Some(theme.palette_selected_bg));
}

#[test]
fn paint_editor_pane_snippet_placeholder_background_highlights_active_tabstop() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();

    let mut tab =
        EditorTabState::from_file(TabId::new(1), PathBuf::from("snippet.rs"), "\n", &config);
    let snippet = Snippet::parse("fn ${1:name}(${2:arg}) { $0 }");
    tab.insert_snippet(0..0, &snippet, Vec::new(), config.tab_size);
    tab.buffer.clear_selection();
    tab.buffer.set_cursor(0, 0);
    pane.tabs.push(tab);
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let theme = Theme::default();
    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    let y = layout.content_area.y;
    let highlighted = buf.cell(layout.content_area.x + 3, y).unwrap();
    let untouched = buf.cell(layout.content_area.x + 1, y).unwrap();
    assert_eq!(highlighted.symbol, "n");
    assert_eq!(highlighted.style.bg, Some(theme.palette_selected_bg));
    assert_eq!(untouched.style.bg, Some(theme.editor_bg));
}

#[test]
fn paint_editor_pane_indent_guides_do_not_overwrite_code() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    pane.tabs.push(EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("test.rs"),
        "    fn main() {}\n",
        &config,
    ));
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);

    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    // A 4-space indent draws a guide at the start of the indent level: col 0 (0-based).
    let y = layout.content_area.y;
    let x_guide = layout.content_area.x;
    let x_code = layout.content_area.x + 4;
    assert_eq!(buf.cell(x_guide, y).unwrap().symbol, "\u{250A}");
    assert_eq!(buf.cell(x_code, y).unwrap().symbol, "f");
}

#[test]
fn paint_editor_pane_indent_guides_respect_selection_background() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let mut tab = EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("test.rs"),
        "    fn main() {}\n",
        &config,
    );
    let sel = Selection::between((0, 0), (0, 6));
    tab.buffer.set_selection(Some(sel));
    pane.tabs.push(tab);
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);

    let theme = Theme::default();
    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    let y = layout.content_area.y;
    let x_guide = layout.content_area.x;
    let cell = buf.cell(x_guide, y).unwrap();
    assert_eq!(cell.symbol, "\u{250A}");
    assert_eq!(cell.style.bg, Some(theme.palette_selected_bg));
    assert_eq!(cell.style.fg, Some(theme.indent_guide_fg));
    assert!(cell.style.mods.contains(crate::ui::core::style::Mod::DIM));
}

#[test]
fn paint_editor_pane_long_file_draws_vertical_scrollbar() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let text = (0..120)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    pane.tabs.push(EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("long.rs"),
        &text,
        &config,
    ));
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let scrollbar = layout
        .v_scrollbar_area
        .expect("vertical scrollbar should be visible");

    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        default_render_options(true),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    let mut thumb_cells = 0usize;
    let mut track_cells = 0usize;
    for y in scrollbar.y..scrollbar.bottom() {
        let cell = buf.cell(scrollbar.x, y).expect("scrollbar cell");
        if cell.symbol == "█" {
            thumb_cells += 1;
        } else if cell.symbol == "│" {
            track_cells += 1;
        }
    }

    assert!(thumb_cells > 0, "scrollbar thumb should be drawn");
    assert!(track_cells > 0, "scrollbar track should be drawn");
}

#[test]
fn paint_editor_pane_long_file_hides_vertical_scrollbar_when_not_hovered() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let text = (0..120)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    pane.tabs.push(EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("long.rs"),
        &text,
        &config,
    ));
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let scrollbar = layout
        .v_scrollbar_area
        .expect("vertical scrollbar should be visible");

    let mut painter = Painter::new();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &Theme::default(),
        default_render_options(false),
        None,
    );

    let mut backend = TestBackend::new(layout.area.w, layout.area.h);
    backend.draw(layout.area, painter.cmds());
    let buf = backend.buffer();

    for y in scrollbar.y..scrollbar.bottom() {
        let cell = buf.cell(scrollbar.x, y).expect("scrollbar cell");
        assert_ne!(cell.symbol, "█");
        assert_ne!(cell.symbol, "│");
    }
}

#[test]
fn paint_editor_pane_vertical_scrollbar_thumb_moves_with_line_offset() {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let text = (0..160)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    pane.tabs.push(EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from("long.rs"),
        &text,
        &config,
    ));
    pane.active = 0;

    let layout = crate::views::compute_editor_pane_layout(Rect::new(0, 0, 40, 6), &pane, &config);
    let scrollbar = layout
        .v_scrollbar_area
        .expect("vertical scrollbar should be visible");

    let thumb_top_at = |pane: &EditorPaneState| -> u16 {
        let mut painter = Painter::new();
        paint_editor_pane(
            &mut painter,
            &layout,
            pane,
            &config,
            &Theme::default(),
            default_render_options(true),
            None,
        );

        let mut backend = TestBackend::new(layout.area.w, layout.area.h);
        backend.draw(layout.area, painter.cmds());
        let buf = backend.buffer();

        (scrollbar.y..scrollbar.bottom())
            .find(|&y| buf.cell(scrollbar.x, y).is_some_and(|c| c.symbol == "█"))
            .expect("thumb top")
    };

    {
        let tab = pane
            .active_tab_mut()
            .expect("tab should exist for scrollbar test");
        tab.viewport.follow_cursor = false;
    }
    let top_before = thumb_top_at(&pane);

    {
        let tab = pane
            .active_tab_mut()
            .expect("tab should exist for scrollbar test");
        tab.viewport.line_offset = 60;
    }
    let top_after = thumb_top_at(&pane);

    assert!(top_after > top_before);
}

#[test]
fn folded_lines_do_not_shift_the_highlights_below_them() {
    let config = EditorConfig::default();
    let text = "fn alpha() {}\n// hidden\n\nstruct Gamma;\n";
    let tab = EditorTabState::from_file(TabId::new(1), "test.rs".into(), text, &config);

    let highlights =
        highlight_rows(&tab, &[0, 3].map(ScreenRow::text), 0..80, 4).expect("syntax available");
    let all = highlight_rows(&tab, &[0, 1, 2, 3].map(ScreenRow::text), 0..80, 4)
        .expect("syntax available");
    assert_eq!(highlights, [all[0].clone(), all[3].clone()]);
    assert!(!highlights[1].is_empty());
}

/// 画出 `tab`，返回每一行的文字和底色是 `bg` 的部分。
fn painted(
    tab: EditorTabState,
    bg: Color,
    setup: impl FnOnce(&mut EditorPaneState),
) -> Vec<(String, String)> {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    let markdown = MarkdownDocument::new(tab.buffer.rope(), 0, None);
    pane.tabs.push(tab);
    setup(&mut pane);
    let area = Rect::new(0, 0, 24, 8);
    let layout = crate::views::compute_editor_pane_layout(area, &pane, &config);
    let mut painter = Painter::new();
    let options = default_render_options(false);
    let theme = Theme::default();
    paint_editor_pane(
        &mut painter,
        &layout,
        &pane,
        &config,
        &theme,
        options,
        Some(&markdown),
    );
    let mut backend = TestBackend::new(area.w, area.h);
    backend.draw(area, painter.cmds());
    let content = layout.content_area;
    let rows = (content.y..content.bottom()).map(|y| {
        let cells = (content.x..content.right()).map(|x| backend.buffer().cell(x, y).unwrap());
        let text: String = cells.clone().map(|cell| cell.symbol.as_str()).collect();
        let marked = cells.filter(|cell| cell.style.bg == Some(bg));
        let marked: String = marked.map(|cell| cell.symbol.as_str()).collect();
        (text.trim_end().to_string(), marked.trim_end().to_string())
    });
    rows.collect()
}

#[test]
fn markdown_rows_show_the_selection_and_matches_where_the_text_is() {
    let theme = Theme::default();
    let open = || {
        let text = "one\n**two** three\nfour\n";
        let config = EditorConfig::default();
        EditorTabState::from_file(TabId::new(1), "a.md".into(), text, &config)
    };
    let mut tab = open();
    let selection = Selection::between((0, 1), (1, 9));
    tab.buffer.set_selection(Some(selection));
    tab.buffer.set_cursor(3, 0);
    let rows = painted(tab, theme.palette_selected_bg, |_| {});
    assert_eq!(rows[0], ("one".into(), "ne".into()));
    assert_eq!(rows[1], ("two three".into(), "two t".into()));
    assert_eq!(rows[2], ("four".into(), "".into()));

    let mut tab = open();
    tab.buffer.set_cursor(3, 0);
    let rows = painted(tab, theme.search_match_bg, |pane| {
        pane.search_bar.show(SearchBarMode::Search);
        pane.search_bar.query.pattern = "three".into();
        let matcher = pane.search_bar.query.compile().unwrap();
        pane.search_bar.matches = matcher.find("one\n**two** three\nfour\n").collect();
    });
    assert!(
        rows.contains(&("two three".into(), "three".into())),
        "{rows:?}"
    );
}

#[test]
fn scrolling_sideways_keeps_text_in_its_column() {
    let config = EditorConfig::default();
    // 横向滚到一个 Tab 和一个宽字符中间，后面的字仍在原来的列上。
    let text = "\tab\n中文字\n0123456789\n";
    let mut tab = EditorTabState::from_file(TabId::new(1), "a.txt".into(), text, &config);
    tab.viewport.horiz_offset = 1;
    tab.viewport.follow_cursor = false;
    let rows = painted(tab, Theme::default().palette_selected_bg, |_| {});
    let texts: Vec<&str> = rows.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(texts[0], "       ab");
    assert!(texts[1].starts_with(" 文"), "{texts:?}");
    assert_eq!(texts[2], "123456789");
}

#[test]
fn a_very_long_line_is_highlighted_where_it_is_visible() {
    let config = EditorConfig::default();
    let text = format!("let a = [{}];\n", "\"s\", ".repeat(20_000));
    let tab = EditorTabState::from_file(TabId::new(1), "a.js".into(), &text, &config);
    let highlights = highlight_rows(&tab, &[ScreenRow::text(0)], 50_000..50_080, 4).unwrap();
    let spans = &highlights[0];
    // 每 5 个字节一个字符串。
    assert!((15..=17).contains(&spans.len()), "{spans:?}");
    assert!(spans
        .iter()
        .all(|span| (50_000..=50_080).contains(&span.start)));
    let first = spans.iter().find(|span| span.start > 50_000).unwrap();
    assert_eq!(&text[first.start..first.end], "\"s\"");
}

#[test]
fn every_cursor_is_visible_in_markdown_too() {
    for path in ["a.txt", "a.md"] {
        let config = EditorConfig::default();
        let text = "one\n**two**\n**three**\n";
        let mut tab = EditorTabState::from_file(TabId::new(1), path.into(), text, &config);
        tab.add_cursor_at(1, 2, config.tab_size);
        let mut pane = EditorPaneState::new();
        let markdown = MarkdownDocument::new(tab.buffer.rope(), 0, None);
        pane.tabs.push(tab);
        let area = Rect::new(0, 0, 24, 6);
        let layout = crate::views::compute_editor_pane_layout(area, &pane, &config);
        let mut painter = Painter::new();
        let (options, theme) = (default_render_options(false), Theme::default());
        let markdown = path.ends_with(".md").then_some(&markdown);
        paint_editor_pane(
            &mut painter,
            &layout,
            &pane,
            &config,
            &theme,
            options,
            markdown,
        );
        let mut backend = TestBackend::new(area.w, area.h);
        backend.draw(area, painter.cmds());

        let content = layout.content_area;
        let mut reversed = Vec::new();
        for y in content.y..content.bottom() {
            for x in content.x..content.right() {
                let cell = backend.buffer().cell(x, y).unwrap();
                if cell.style.mods.contains(Mod::REVERSE) {
                    reversed.push((y - content.y, x - content.x, cell.symbol.clone()));
                }
            }
        }
        assert_eq!(reversed.len(), 1, "{path}: {reversed:?}");
        // 终端光标在主光标上，另外一个反显；所在行显示原文。
        let row = content.y + reversed[0].0;
        let cells = (content.x..content.right()).map(|x| backend.buffer().cell(x, row).unwrap());
        let shown: String = cells.map(|cell| cell.symbol.as_str()).collect();
        let expected = if reversed[0].0 == 0 { "one" } else { "**two**" };
        assert_eq!(shown.trim_end(), expected, "{path}");
    }
}

#[test]
fn clicking_in_a_markdown_code_block_counts_tabs() {
    let config = EditorConfig::default();
    let text = "top\n```\n\tab\n```\n";
    let tab = EditorTabState::from_file(TabId::new(1), "a.md".into(), text, &config);
    let markdown = MarkdownDocument::new(tab.buffer.rope(), 0, None);
    let click = |x| super::super::coord::resolve_source_col(&tab, Some(&markdown), 2, x, 4);
    assert_eq!([0, 3, 4, 5, 6].map(click), [0, 1, 1, 2, 3].map(Some));
}
