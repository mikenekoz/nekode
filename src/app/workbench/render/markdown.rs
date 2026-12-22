//! Markdown 正文里的图片和公式。图片在它那一行的下面，正文为它空出几行；公式盖住自己的原文，
//! 光标进去时原文露出来，公式挪到下面。

use super::super::Workbench;
use crate::core::text_window::column_of;
use crate::kernel::editor::{ExtraRows, ScreenRow};
use crate::kernel::EditorAction;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Style};
use crate::ui::core::theme_adapter::color_to_rgb;
use crate::views::editor::coord::shows_source;
use crate::views::markdown::MarkdownDocument;
use crate::views::math::{FormulaView, PlacedFormula};
use crate::views::{effective_viewport, EditorPaneLayout, Picture};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// 图片最高占正文的几分之几，好让上下的文字也露出来。
const MAX_HEIGHT: (u16, u16) = (2, 3);
/// 窗口再宽，公式也只在这么多列以内居中，免得离左边的正文太远。
const FORMULA_COLUMN: u16 = 80;

/// 正文里的一张图片或一个公式。
struct Embedded {
    /// 盖住源码的哪几行，没有盖住的是空的。
    covered: Range<usize>,
    /// 盖不下的部分跟在源码第几行下面。
    line: usize,
    cols: u16,
    rows: usize,
    content: Content,
}

enum Content {
    Picture(PathBuf),
    Formula(FormulaView),
}

impl Embedded {
    /// 第 `line` 行下面要空出几行。
    fn extra_rows(&self) -> usize {
        self.rows.saturating_sub(self.covered.len())
    }

    /// 屏幕上的 `row` 显示的是它的第几行。
    fn row_at(&self, row: ScreenRow) -> Option<usize> {
        let at = match usize::try_from(row.part).ok()? {
            0 => {
                row.line - Some(self.covered.start).filter(|_| self.covered.contains(&row.line))?
            }
            part if row.line == self.line => self.covered.len() + part - 1,
            _ => return None,
        };
        // 原文比公式高时，公式居中。
        let above = self.covered.len().saturating_sub(self.rows) / 2;
        at.checked_sub(above).filter(|at| *at < self.rows)
    }

    /// 在屏幕上露出来的部分：从屏幕第几行、它自己的第几行开始，共几行。
    fn shown(&self, rows: &[ScreenRow]) -> Option<(u16, u16, u16)> {
        let mut shown = rows.iter().map(|row| self.row_at(*row)).enumerate();
        let (y, first) = shown.find_map(|(y, at)| Some((y, at?)))?;
        let len = shown
            .take_while(|(index, at)| *at == Some(first + index - y))
            .count();
        Some((y as u16, first as u16, len as u16 + 1))
    }
}

impl Workbench {
    /// 当前 Markdown 里要显示的图片。还不知道多大的先不显示，打不开的留一行写原因。
    fn embedded_pictures(
        &mut self,
        layout: &EditorPaneLayout,
        cell_pixels: Option<(u16, u16)>,
    ) -> Vec<Embedded> {
        let Some(tab) = self.store.state().active_tab() else {
            return Vec::new();
        };
        let doc = self.render_cache.markdown_docs.get(&tab.id);
        let dir = tab.path.as_deref().and_then(Path::parent);
        let (Some(doc), Some(dir)) = (doc, dir) else {
            return Vec::new();
        };
        let max_rows = layout.editor_area.h * MAX_HEIGHT.0 / MAX_HEIGHT.1;
        let space = (layout.content_area.w, max_rows);
        let pictures = doc.pictures().iter().filter_map(|picture| {
            let path = picture.path(dir)?;
            let (cols, rows) = match self.pictures.size(&path)? {
                Ok(size) => Picture::cells(*size, space, cell_pixels),
                Err(_) => (space.0, 1),
            };
            Some(Embedded {
                covered: 0..0,
                line: picture.row,
                cols,
                rows: rows.into(),
                content: Content::Picture(path),
            })
        });
        pictures.collect()
    }

    /// 当前 Markdown 里自己占几行的公式。显示原文的不在里面。
    fn embedded_formulas(&mut self, layout: &EditorPaneLayout) -> Vec<Embedded> {
        let color = color_to_rgb(self.theme.core.palette_fg, &self.theme.palette);
        let Some(tab) = self.store.state().active_tab() else {
            return Vec::new();
        };
        let Some(doc) = self.render_cache.markdown_docs.get(&tab.id) else {
            return Vec::new();
        };
        let formulas = doc.math().iter().filter_map(|math| {
            let mut view = doc.math_view(math, layout.content_area.w);
            let mut covered = math.rows.clone();
            if shows_source(tab, doc, math.rows.start) {
                view = self
                    .formulas
                    .preview((tab.id, math.rows.start), view, color);
                covered = 0..0;
            }
            let cols = match &view {
                FormulaView::Pixels(formula) => formula.place.cols,
                FormulaView::Text(rows) => column_of(rows.first()?, usize::MAX, 1) as u16,
                FormulaView::Invalid(_) | FormulaView::Source => return None,
            };
            Some(Embedded {
                covered,
                line: math.rows.end - 1,
                cols,
                rows: view.rows(),
                content: Content::Formula(view),
            })
        });
        formulas.collect()
    }

    fn embedded(
        &mut self,
        layout: &EditorPaneLayout,
        cell_pixels: Option<(u16, u16)>,
    ) -> Vec<Embedded> {
        let mut embedded = self.embedded_pictures(layout, cell_pixels);
        embedded.extend(self.embedded_formulas(layout));
        embedded
    }

    /// 画正文之前，先为图片和公式空出地方。只有这时才知道一行有多宽、它们占几行。
    pub(super) fn make_room_for_embedded(
        &mut self,
        layout: &EditorPaneLayout,
        cell_pixels: Option<(u16, u16)>,
    ) {
        if self.formulas.begin_frame(cell_pixels) {
            let docs = self.render_cache.markdown_docs.values_mut();
            docs.for_each(MarkdownDocument::measure_again);
        }
        let embedded = self.embedded(layout, cell_pixels);
        let rows = embedded.iter().map(|item| (item.line, item.extra_rows()));
        let rows: ExtraRows = rows.filter(|(_, extra)| *extra > 0).collect();
        let tab = self.store.state().active_tab();
        if tab.is_some_and(|tab| tab.extra_rows != rows) {
            let pane = self.active_editor_pane();
            self.dispatch_editor(EditorAction::SetExtraRows { pane, rows });
        }
    }

    pub(super) fn render_embedded(&mut self, backend: &mut dyn Backend, layout: &EditorPaneLayout) {
        let Some(tab) = self.active_editor_tab().filter(|tab| tab.is_markdown()) else {
            return;
        };
        let config = &self.store.state().editor.config;
        let rows = tab.screen_rows(&effective_viewport(tab, layout, config));
        let area = layout.content_area;
        for item in self.embedded(layout, backend.cell_pixels()) {
            let Some((y, first_row, len)) = item.shown(&rows) else {
                continue;
            };
            let place = Rect::new(area.x, area.y + y, item.cols, len);
            match &item.content {
                Content::Picture(path) => {
                    let size = (item.cols, item.rows as u16);
                    self.pictures.keep_fresh(path);
                    self.draw_picture(backend, path, size, place, first_row);
                }
                Content::Formula(view) => {
                    let column = area.w.min(FORMULA_COLUMN);
                    let x = area.x + column.saturating_sub(item.cols) / 2;
                    let place = Rect { x, ..place };
                    self.draw_formula(backend, view, place, first_row);
                }
            }
        }
        self.render_inline_formulas(backend, area, &rows);
        self.render_formula_errors(backend, area, &rows);
    }

    /// 从公式的第 `first_row` 行起画进 `place`。
    fn draw_formula(
        &mut self,
        backend: &mut dyn Backend,
        view: &FormulaView,
        place: Rect,
        first_row: u16,
    ) {
        let color = self.theme.core.palette_fg;
        match view {
            FormulaView::Pixels(formula) => {
                let color = color_to_rgb(color, &self.theme.palette);
                if let Some(image) = self.formulas.image(formula, color) {
                    backend.draw_image(place, image, first_row);
                }
            }
            FormulaView::Text(rows) => {
                let mut painter = Painter::new();
                let rows = rows.iter().skip(first_row.into());
                for (y, row) in (place.y..place.bottom()).zip(rows) {
                    let style = Style::default().fg(color);
                    painter.text_clipped(Pos::new(place.x, y), row.as_str(), style, place);
                }
                backend.draw(place, painter.cmds());
            }
            FormulaView::Invalid(_) | FormulaView::Source => {}
        }
    }

    /// 夹在文字里、画成图片的公式。正文已经给它们留好了空白。
    fn render_inline_formulas(
        &mut self,
        backend: &mut dyn Backend,
        area: Rect,
        rows: &[ScreenRow],
    ) {
        let (Some(tab), Some(doc)) = (self.active_editor_tab(), self.active_markdown()) else {
            return;
        };
        let (theme, palette) = (&self.theme.core, &self.theme.palette);
        let tab_size = self.store.state().editor.config.tab_size;
        let skip = tab.viewport.horiz_offset;
        let base = Style::default().fg(theme.palette_fg);
        let mut found: Vec<(Rect, Color, PlacedFormula)> = Vec::new();
        for (y, row) in (area.y..).zip(rows) {
            if !row.is_text() || shows_source(tab, doc, row.line) {
                continue;
            }
            let line = doc.render_line(row.line, tab.buffer.rope(), area.w.into());
            for (column, color, formula) in line.formulas(tab_size, theme, base) {
                // 左边滚出去了一部分的不画。
                let Some(x) = column.checked_sub(skip).filter(|x| *x < area.w.into()) else {
                    continue;
                };
                let width = formula.place.cols.min(area.w - x as u16);
                let place = Rect::new(area.x + x as u16, y, width, 1);
                let color = color.unwrap_or(theme.palette_fg);
                found.push((place, color, formula.clone()));
            }
        }
        let palette = *palette;
        for (place, color, formula) in found {
            if let Some(image) = self.formulas.image(&formula, color_to_rgb(color, &palette)) {
                backend.draw_image(place, image, 0);
            }
        }
    }

    /// 写错的公式，在原文后面写上哪里错了。
    fn render_formula_errors(&self, backend: &mut dyn Backend, area: Rect, rows: &[ScreenRow]) {
        let (Some(tab), Some(doc)) = (self.active_editor_tab(), self.active_markdown()) else {
            return;
        };
        let tab_size = self.store.state().editor.config.tab_size;
        let style = Style::default().fg(self.theme.core.error_fg);
        let mut painter = Painter::new();
        for math in doc.math() {
            let last = ScreenRow::text(math.rows.end - 1);
            let Some(y) = rows.iter().position(|row| *row == last) else {
                continue;
            };
            let FormulaView::Invalid(message) = doc.math_view(math, area.w) else {
                continue;
            };
            let line = tab.buffer.line(last.line);
            let end = column_of(&line, usize::MAX, tab_size) + 2;
            let x = end.saturating_sub(tab.viewport.horiz_offset);
            if x < area.w.into() {
                let at = Pos::new(area.x + x as u16, area.y + y as u16);
                painter.text_clipped(at, message, style, area);
            }
        }
        backend.draw(area, painter.cmds());
    }
}
