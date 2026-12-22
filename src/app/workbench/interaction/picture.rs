use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crate::ui::core::geom::Pos;

impl Workbench {
    /// 查看器开着时的按键。返回 `false` 表示查看器已收起，这个键照常生效，例如 Ctrl+P。
    pub(super) fn handle_picture_key(&mut self, event: &KeyEvent) -> bool {
        let is_plain = event.modifiers.is_empty() || event.modifiers == KeyModifiers::SHIFT;
        match event.code {
            KeyCode::Left | KeyCode::Up => self.pictures.view_neighbor(-1),
            KeyCode::Right | KeyCode::Down => self.pictures.view_neighbor(1),
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char(' ' | 'q')
                if event.modifiers.is_empty() =>
            {
                self.pictures.viewing = None;
            }
            // 不小心按到的，不要改了后面看不见的文件。
            KeyCode::Char(_) | KeyCode::Enter if is_plain => {}
            KeyCode::Backspace | KeyCode::Delete => {}
            KeyCode::Tab | KeyCode::BackTab if !event.modifiers.contains(KeyModifiers::CONTROL) => {
            }
            _ => {
                self.pictures.viewing = None;
                return false;
            }
        }
        true
    }

    /// 点浮层外面关闭。
    pub(in super::super) fn handle_picture_mouse(&mut self, event: &MouseEvent) -> EventResult {
        let at = Pos::from(event);
        let inside = self
            .frame_layout
            .picture_viewer
            .is_some_and(|area| area.contains(at));
        if inside || !matches!(event.kind, MouseEventKind::Down(MouseButton::Left)) {
            return EventResult::Ignored;
        }
        self.pictures.viewing = None;
        EventResult::Consumed
    }
}
