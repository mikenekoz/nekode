use super::*;
use crate::kernel::services::ports::EditorConfig;
use crate::ui::backend::test::TestBackend;
use crate::ui::backend::Backend;

fn pane(paths: &[&str], active: usize) -> EditorPaneState {
    let config = EditorConfig::default();
    let mut pane = EditorPaneState::new();
    for (i, path) in paths.iter().enumerate() {
        let id = TabId::new(i as u64 + 1);
        let tab = EditorTabState::from_file(id, path.into(), "", &config);
        pane.tabs.push(tab);
    }
    pane.active = active;
    pane
}

fn screen(row: &TabRow, pane: &EditorPaneState, hovered: Option<usize>) -> String {
    let mut painter = Painter::new();
    row.paint(&mut painter, pane, &Theme::default(), hovered);
    let mut backend = TestBackend::new(row.area.w, 1);
    backend.draw(row.area, painter.cmds());
    let cells = (0..row.area.w).map(|x| backend.buffer().cell(x, 0).unwrap().symbol.clone());
    cells.collect::<String>().trim_end().to_string()
}

fn laid_out(pane: &EditorPaneState, width: u16) -> TabRow {
    let mut row = TabRow::default();
    row.layout(Rect::new(0, 0, width, 1), pane);
    row
}

#[test]
fn the_mark_shows_what_a_click_on_it_is_about() {
    let mut pane = pane(&["a.rs", "b.rs", "c.rs"], 0);
    pane.tabs[1].dirty = true;
    let row = laid_out(&pane, 40);
    assert_eq!(screen(&row, &pane, None), "▎a.rs ×  b.rs ●  c.rs");
    assert_eq!(screen(&row, &pane, Some(1)), "▎a.rs ×  b.rs ×  c.rs");
    assert_eq!(row.hit(Pos::new(3, 0)), Some(TabRowHit::Title(0)));
    assert_eq!(row.hit(Pos::new(6, 0)), Some(TabRowHit::Close(0)));
    assert_eq!(row.hit(Pos::new(8, 0)), Some(TabRowHit::Title(1)));
    assert_eq!(row.hit(Pos::new(30, 0)), None);
    assert_eq!(row.hit(Pos::new(3, 1)), None);
}

#[test]
fn files_with_the_same_name_show_the_folder_that_tells_them_apart() {
    let paths = ["/w/x/a/mod.rs", "/w/y/a/mod.rs", "/w/b/mod.rs", "/w/lib.rs"];
    let pane = pane(&paths, 3);
    let row = laid_out(&pane, 80);
    let text = screen(&row, &pane, None);
    let shown = " mod.rs x/a    mod.rs y/a    mod.rs b   ▎lib.rs ×";
    assert_eq!(text, shown);
}

#[test]
fn tabs_that_do_not_fit_scroll_and_the_active_one_stays_visible() {
    let paths = ["a1.rs", "a2.rs", "a3.rs", "a4.rs", "a5.rs", "a6.rs"];
    let mut pane = pane(&paths, 0);
    let mut row = laid_out(&pane, 36);
    let shown = |row: &TabRow| row.slots.iter().map(|slot| slot.index).collect::<Vec<_>>();
    assert_eq!(shown(&row), [0, 1, 2]);
    assert!(screen(&row, &pane, None).ends_with("3›"));

    let area = row.area;
    pane.active = 4;
    row.layout(area, &pane);
    assert!(shown(&row).contains(&4));
    let before = shown(&row);
    // 点看得见的标签，标签栏不动。
    pane.active = before[0];
    row.layout(area, &pane);
    assert_eq!(shown(&row), before);

    // 活动标签可以滚出去，不会自己弹回来。
    assert_eq!(row.hit(Pos::new(0, 0)), Some(TabRowHit::Earlier));
    row.page(false);
    row.layout(area, &pane);
    row.page(false);
    row.layout(area, &pane);
    assert_eq!(shown(&row)[0], 0);
    assert_eq!(row.hit(Pos::new(35, 0)), Some(TabRowHit::Later));
    for _ in 0..9 {
        row.scroll_by(1);
        row.layout(area, &pane);
    }
    assert_eq!(shown(&row), [3, 4, 5]);

    // 关掉几个之后都放得下了，左边不留白。
    pane.tabs.truncate(3);
    pane.active = 2;
    row.layout(area, &pane);
    assert_eq!(shown(&row), [0, 1, 2]);
}

#[test]
fn dropping_a_tab_inserts_it_next_to_the_pointer() {
    let pane = pane(&["a.rs", "b.rs"], 0);
    let row = laid_out(&pane, 40);
    let at = |x| row.insertion(Pos::new(x, 0));
    assert_eq!(at(1), Some((0, 0)));
    assert_eq!(at(6), Some((1, 8)));
    assert_eq!(at(14), Some((2, 16)));
    assert_eq!(at(39), Some((2, 16)));
    assert_eq!(row.insertion(Pos::new(1, 1)), None);
}

#[test]
fn everything_stays_inside_the_row_at_any_width() {
    let long = "/w/quite/a/long/path/this-is-a-very-long-file-name-with-中文.rs";
    let pane = pane(&["/w/a/mod.rs", long, "/w/b/mod.rs", "/w/lib.rs"], 1);
    for width in 0..90 {
        let row = laid_out(&pane, width);
        for x in 0..width {
            let hit = row.insertion(Pos::new(x, 0));
            assert!(hit.is_none_or(|(index, x)| index <= 4 && x < width));
        }
        assert!(width == 0 || row.slots.iter().any(|slot| slot.index == 1));
    }
}
