//! 底部的批注栏。它占掉正文下面的几行，不盖住任何东西。

use super::super::Workbench;
use crate::core::Command;
use crate::kernel::notes::Place;
use crate::kernel::FocusTarget;
use crate::ui::backend::Backend;
use crate::ui::core::geom::Rect;
use crate::ui::core::painter::Painter;
use crate::views::{NoteBarLayout, NoteBarPainter};

impl Workbench {
    /// 从 `area` 底下切出批注栏并画好，返回剩下的地方。
    pub(super) fn render_note_bar(&mut self, backend: &mut dyn Backend, area: Rect) -> Rect {
        self.frame_layout.note_bar = None;
        let state = self.store.state();
        let Some((note, writing)) = state.notes.writing() else {
            return area;
        };
        // 再高也要留一半给代码。
        let height = NoteBarLayout::height(note, area.w).min((area.h / 2).max(3));
        let (rest, bar) = area.split_bottom(height);
        let layout = NoteBarLayout::new(bar, note, writing);
        let file = |place: &Place| state.relative_label(&place.path);
        let add = self.key_label_for(&Command::AddNote);
        let view = NoteBarPainter {
            note,
            writing,
            is_focused: state.ui.focus == FocusTarget::NoteBar,
            files: note.places.iter().map(file).collect(),
            hint: match add {
                Some(key) => format!("{key} add code · Enter save · Esc hide"),
                None => "Enter save · Esc hide".to_string(),
            },
            theme: &self.theme.core,
        };
        let mut painter = Painter::new();
        view.paint(&mut painter, &layout);
        backend.draw(bar, painter.cmds());
        self.frame_layout.note_bar = Some(layout);
        rest
    }

    /// 正在批注栏里写意见时，光标画在哪。
    pub(super) fn note_bar_cursor(&self) -> Option<(u16, u16)> {
        let layout = self.frame_layout.note_bar.as_ref()?;
        let (note, writing) = self.store.state().notes.writing()?;
        if writing.place.is_some() {
            return None;
        }
        let at = layout.caret(note, writing.cursor)?;
        Some((at.x, at.y))
    }
}
