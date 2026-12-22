use super::super::Workbench;
use crate::core::color::{Rgb, SyntaxColorGroup};
use crate::kernel::editor::EditorTabState;
use crate::kernel::ProblemSeverity;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::Style;
use crate::ui::core::theme_adapter::color_to_rgb;
use crate::views::{
    change_color, severity_color, EditorPaneLayout, MinimapInk, MinimapTile, MinimapView,
};
use crate::views::{TileSource, MINIMAP_TILE_ROWS};
use rustc_hash::FxHasher;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

impl Workbench {
    pub(super) fn render_minimap(&mut self, backend: &mut dyn Backend, layout: &EditorPaneLayout) {
        let cell_pixels = backend.cell_pixels();
        let lines_per_row = MinimapTile::lines_per_row(cell_pixels.is_some());
        self.frame_layout.minimap = self.minimap_view(layout, lines_per_row);
        let editor = &self.store.state().editor;
        let tab = editor.pane(self.active_editor_pane());
        let (Some(view), Some(tab)) = (self.frame_layout.minimap, tab.and_then(|p| p.active_tab()))
        else {
            return;
        };

        let mut painter = Painter::new();
        let (slider_y, slider_h) = view.slider;
        let slider = Rect::new(view.area.x, view.area.y + slider_y, view.area.w, slider_h);
        let theme = &self.theme.core;
        painter.fill_rect(view.area, Style::default().bg(theme.editor_bg));
        painter.fill_rect(slider, Style::default().bg(theme.minimap_slider_bg()));
        backend.draw(view.area, painter.cmds());

        let ink = self.minimap_ink(editor.config.tab_size);
        let marks = self.minimap_marks(tab);
        let changes = self.minimap_changes(tab);
        let lines_per_tile = MINIMAP_TILE_ROWS * lines_per_row;
        self.minimap.begin_frame(tab.id, tab.edit_version);
        for (index, first_row, area) in view.tiles() {
            let first_line = index * lines_per_tile;
            if first_line >= tab.buffer.len_lines() {
                break;
            }
            let marks = marks.range(first_line..first_line + lines_per_tile);
            let marks: BTreeMap<usize, Rgb> = marks.map(|(line, color)| (*line, *color)).collect();
            let changes = changes.range(first_line..first_line + lines_per_tile);
            let changes: BTreeMap<usize, Rgb> = changes.map(|(line, rgb)| (*line, *rgb)).collect();
            let mut stamp = FxHasher::default();
            let revision = (tab.edit_version, tab.syntax_revision());
            (revision, &marks, &changes, &ink, cell_pixels).hash(&mut stamp);
            let source = || TileSource {
                rope: tab.buffer.rope().clone(),
                syntax: tab.syntax().map(|s| (s.language(), s.trees().clone())),
                marks: marks.clone(),
                changes: changes.clone(),
                ink: ink.clone(),
            };
            let key = (tab.id, index);
            match self.minimap.tile(key, stamp.finish(), cell_pixels, source) {
                Some(MinimapTile::Pixels(image)) => {
                    backend.draw_image(area, image, first_row as u16);
                }
                Some(MinimapTile::Dots(cells)) => {
                    let mut painter = Painter::new();
                    let shown = cells.chunks(crate::views::MINIMAP_COLS as usize);
                    for (y, row) in (area.y..area.bottom()).zip(shown.skip(first_row)) {
                        for (x, (dots, color)) in (area.x..).zip(row) {
                            let color = Style::default().fg(self.theme.show_rgb(*color));
                            painter.text_clipped(Pos::new(x, y), dots.to_string(), color, area);
                        }
                    }
                    backend.draw(area, painter.cmds());
                }
                None => {}
            }
        }
    }

    fn minimap_view(&self, layout: &EditorPaneLayout, lines_per_row: usize) -> Option<MinimapView> {
        let tab = self.active_editor_tab()?;
        Some(MinimapView::new(
            layout.minimap_area?,
            lines_per_row,
            tab.buffer.len_lines(),
            tab.viewport.line_offset,
            layout.editor_area.h as usize,
        ))
    }

    fn minimap_ink(&self, tab_size: u8) -> MinimapInk {
        let rgb = |color| color_to_rgb(color, &self.theme.palette);
        let theme = &self.theme.core;
        let mut syntax = [rgb(theme.palette_fg); SyntaxColorGroup::COUNT];
        for (color, group) in syntax.iter_mut().zip(theme.syntax_colors) {
            *color = rgb(group);
        }
        MinimapInk {
            text: rgb(theme.palette_fg),
            syntax,
            tab_size: tab_size.max(1).into(),
        }
    }

    /// 和上次提交不一样的行。
    fn minimap_changes(&self, tab: &EditorTabState) -> BTreeMap<usize, Rgb> {
        let hunks = tab.changes().map_or(&[][..], |changes| changes.hunks());
        let last = tab.buffer.len_lines() - 1;
        let lines = hunks.iter().flat_map(|hunk| {
            let start = hunk.new.start.min(last);
            start..hunk.new.end.max(start + 1)
        });
        let marks = lines.filter_map(|line| {
            let color = change_color(&self.theme.core, tab.line_change(line)?);
            Some((line, color_to_rgb(color, &self.theme.palette)))
        });
        marks.collect()
    }

    /// 有错误或警告的行；同一行取最严重的。
    fn minimap_marks(&self, tab: &EditorTabState) -> BTreeMap<usize, Rgb> {
        let rope = tab.buffer.rope();
        let mut worst: BTreeMap<usize, ProblemSeverity> = BTreeMap::new();
        for problem in tab.diagnostics().items() {
            if problem.severity <= ProblemSeverity::Warning {
                let line = rope.char_to_line(problem.start.min(rope.len_chars()));
                let severity = worst.entry(line).or_insert(problem.severity);
                *severity = problem.severity.min(*severity);
            }
        }
        let color = |severity| {
            let color = severity_color(&self.theme.core, severity);
            color_to_rgb(color, &self.theme.palette)
        };
        let marks = worst.into_iter();
        marks
            .map(|(line, severity)| (line, color(severity)))
            .collect()
    }
}
