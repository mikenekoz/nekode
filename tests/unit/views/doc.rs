use super::*;
use crate::ui::backend::test::TestBackend;
use crate::ui::backend::Backend;

#[test]
fn tabs_in_code_are_drawn_as_blanks() {
    // 真的输出 `\t` 会让终端移动光标。
    let theme = Theme::default();
    let base = Style::default().bg(theme.popup_bg).fg(theme.palette_fg);
    let line = DocLine::code("\tlog.Fatal(err)", &[]);
    let area = Rect::new(0, 0, 8, 1);
    let mut painter = Painter::new();
    paint_doc_line(&mut painter, area, &line, 0, 4, &theme, base);
    let mut backend = TestBackend::new(area.w, area.h);
    backend.draw(area, painter.cmds());
    let cells = (0..area.w).map(|x| backend.buffer().cell(x, 0).unwrap());
    let text: String = cells.clone().map(|cell| cell.symbol.as_str()).collect();
    assert_eq!(text, "    log.");
    assert!(cells.into_iter().all(|cell| cell.style.bg == base.bg));
}

#[test]
fn later_marks_cover_earlier_ones() {
    let theme = Theme::default();
    let mut line = DocLine::default();
    line.copy("say hello", 4..9);
    line.mark(0, DocSpanKind::Link);
    line.mark(0, DocSpanKind::Heading(1));
    line.mark_source(5..7, DocSpanKind::Match(false));
    line.mark_source(6..8, DocSpanKind::Selection);
    let style = |byte| line.style_at(byte, &theme, Style::default());
    assert_eq!(style(0).fg, Some(theme.md_link_fg));
    assert!(style(0).mods.contains(Mod::BOLD));
    assert_eq!(style(1).bg, Some(theme.search_match_bg));
    assert_eq!(style(2).bg, Some(theme.palette_selected_bg));
    assert_eq!(style(2).fg, Some(theme.palette_selected_fg));
}
