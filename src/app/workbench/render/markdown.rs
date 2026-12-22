//! Markdown 正文里的图片：画在它那一行的下面，正文为它空出几行。

use super::super::Workbench;
use crate::kernel::editor::{ExtraRows, ScreenRow};
use crate::kernel::EditorAction;
use crate::ui::backend::Backend;
use crate::ui::core::geom::Rect;
use crate::views::{effective_viewport, EditorPaneLayout, Picture};
use std::path::{Path, PathBuf};

/// 图片最高占正文的几分之几，好让上下的文字也露出来。
const MAX_HEIGHT: (u16, u16) = (2, 3);

/// 正文里的一张图片。
struct Embedded {
    /// 跟在源码第几行下面。
    line: usize,
    path: PathBuf,
    cols: u16,
    rows: u16,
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
                line: picture.row,
                path,
                cols,
                rows,
            })
        });
        pictures.collect()
    }

    /// 画正文之前，先为图片空出地方。只有这时才知道一行有多宽、图片占几行。
    pub(super) fn make_room_for_pictures(
        &mut self,
        layout: &EditorPaneLayout,
        cell_pixels: Option<(u16, u16)>,
    ) {
        let pictures = self.embedded_pictures(layout, cell_pixels);
        let rows = pictures.iter().map(|p| (p.line, usize::from(p.rows)));
        let rows: ExtraRows = rows.collect();
        let tab = self.store.state().active_tab();
        if tab.is_some_and(|tab| tab.extra_rows != rows) {
            let pane = self.active_editor_pane();
            self.dispatch_editor(EditorAction::SetExtraRows { pane, rows });
        }
    }

    pub(super) fn render_embedded_pictures(
        &mut self,
        backend: &mut dyn Backend,
        layout: &EditorPaneLayout,
    ) {
        let state = self.store.state();
        let Some(tab) = state.active_tab().filter(|tab| !tab.extra_rows.is_empty()) else {
            return;
        };
        let rows = tab.screen_rows(&effective_viewport(tab, layout, &state.editor.config));
        for picture in self.embedded_pictures(layout, backend.cell_pixels()) {
            // 滚到边上时只露出中间的几行。
            let is_part = |row: &&ScreenRow| row.line == picture.line && !row.is_text();
            let Some(top) = rows.iter().position(|row| is_part(&row)) else {
                continue;
            };
            let area = layout.content_area;
            let shown = rows[top..].iter().take_while(is_part).count() as u16;
            let place = Rect::new(area.x, area.y + top as u16, picture.cols, shown);
            let first_row = rows[top].part as u16 - 1;
            let size = (picture.cols, picture.rows);
            self.pictures.keep_fresh(&picture.path);
            self.draw_picture(backend, &picture.path, size, place, first_row);
        }
    }
}
