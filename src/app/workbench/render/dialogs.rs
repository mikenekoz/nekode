//! 屏幕中央的对话框。

use super::super::{Workbench, STATUS_HEIGHT};
use super::{paint_popup, popup_style};
use crate::core::event::{Key, KeyCode};
use crate::core::text_window;
use crate::kernel::InputDialogKind;
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::layout::Insets;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style as UiStyle};
use unicode_width::UnicodeWidthStr;

const CONFIRM_WIDTH: u16 = 64;
const INPUT_WIDTH: u16 = 60;
const BUTTON_GAP: u16 = 3;
const INPUT_PROMPT: &str = "> ";

/// 居中的框，四周各留一格空白，返回中间放内容的部分。
fn dialog_area(screen: UiRect, width: u16, lines: u16) -> (UiRect, UiRect) {
    let w = (width + 4).min(screen.w);
    let h = (lines + 2).min(screen.h);
    let x = screen.x + (screen.w - w) / 2;
    let y = screen.y + (screen.h - h) / 2;
    let popup = UiRect::new(x, y, w, h);
    let margin = Insets {
        left: 2,
        right: 2,
        top: 1,
        bottom: 1,
    };
    (popup, popup.inset(margin))
}

impl Workbench {
    fn dialog_style(&self) -> UiStyle {
        popup_style(&self.theme.core)
    }

    fn dialog_title_style(&self) -> UiStyle {
        self.dialog_style()
            .fg(self.theme.core.header_fg)
            .add_mod(Mod::BOLD)
    }

    /// 一排「按键 说明」。点击它们等于按下那个键。
    fn paint_buttons(
        &mut self,
        painter: &mut Painter,
        row: UiRect,
        buttons: impl IntoIterator<Item = (KeyCode, &'static str)>,
    ) {
        let base = self.dialog_style();
        let key_style = base.fg(self.theme.core.accent_fg);
        let mut rest = row;
        for (key, label) in buttons {
            let key_label = format!("[{}]", Key::simple(key));
            let key_w = key_label.width() as u16 + 1;
            let (button, after) = rest.split_left(key_w + label.width() as u16);
            painter.text_clipped(Pos::new(button.x, button.y), key_label, key_style, button);
            painter.text_clipped(Pos::new(button.x + key_w, button.y), label, base, button);
            self.frame_layout.dialog_buttons.push((button, key));
            rest = after.split_left(BUTTON_GAP).1;
        }
    }

    pub(super) fn paint_confirm_dialog(&mut self, painter: &mut Painter, screen: UiRect) {
        let ui = &self.store.state().ui;
        let Some(dialog) = &ui.confirm_dialog else {
            return;
        };
        let width = CONFIRM_WIDTH.min(screen.w.saturating_sub(4));
        let message = text_window::wrap(&dialog.message, width as usize);
        let is_substituting = ui.substituting.is_some();
        let (screen, cancel) = match is_substituting {
            // 一处处问要不要换时放在最下面，不挡着正文；留一行给阴影。
            true => {
                let below = STATUS_HEIGHT + 1;
                let height = (message.len() as u16 + 4 + below).min(screen.h);
                let bottom = screen.split_bottom(height).1;
                (bottom.split_bottom(below).0, "Stop")
            }
            false => (screen, "Cancel"),
        };
        let (popup, inner) = dialog_area(screen, CONFIRM_WIDTH, message.len() as u16 + 2);
        paint_popup(painter, &self.theme.core, popup);
        for (y, line) in (inner.y..inner.bottom()).zip(message) {
            painter.text_clipped(Pos::new(inner.x, y), line, self.dialog_title_style(), inner);
        }
        let choices = dialog
            .choices
            .iter()
            .map(|choice| (choice.key, choice.label));
        let buttons: Vec<_> = choices.chain([(KeyCode::Esc, cancel)]).collect();
        self.paint_buttons(painter, inner.split_bottom(1).1, buttons);
    }

    pub(super) fn paint_input_dialog(&mut self, painter: &mut Painter, screen: UiRect) {
        let dialog = &self.store.state().ui.input_dialog;
        if !dialog.visible {
            return;
        }
        let base = self.dialog_style();
        let (popup, title, input, below) = input_dialog_rows(screen);
        paint_popup(painter, &self.theme.core, popup);
        let title_style = self.dialog_title_style();
        painter.text_clipped(
            Pos::new(title.x, title.y),
            dialog.title.as_str(),
            title_style,
            title,
        );

        let (prompt, value) = input.split_left(INPUT_PROMPT.width() as u16);
        painter.text_clipped(Pos::new(prompt.x, prompt.y), INPUT_PROMPT, base, prompt);
        let (start, end) = text_window::window(&dialog.value, dialog.cursor, value.w as usize);
        painter.text_clipped(
            Pos::new(value.x, value.y),
            &dialog.value[start..end],
            base,
            value,
        );
        if let Some(error) = dialog.error.as_deref() {
            let style = base.fg(self.theme.core.error_fg);
            painter.text_clipped(Pos::new(below.x, below.y), error, style, below);
        }

        let submit = match dialog.kind {
            Some(InputDialogKind::LspWorkspaceSymbols) => "Search",
            Some(InputDialogKind::ExplorerRename { .. } | InputDialogKind::LspRename { .. }) => {
                "Rename"
            }
            _ => "Create",
        };
        let buttons = [(KeyCode::Enter, submit), (KeyCode::Esc, "Cancel")];
        self.paint_buttons(painter, below.split_bottom(1).1, buttons);
    }

    pub(super) fn input_dialog_cursor(&self) -> Option<(u16, u16)> {
        let dialog = &self.store.state().ui.input_dialog;
        let screen = self.frame_layout.render_area.filter(|_| dialog.visible)?;
        let (_, _, input, _) = input_dialog_rows(screen);
        let (_, value) = input.split_left(INPUT_PROMPT.width() as u16);
        let (start, _) = text_window::window(&dialog.value, dialog.cursor, value.w as usize);
        let before = dialog.value[start..dialog.cursor].width() as u16;
        (!value.is_empty()).then(|| (value.x + before.min(value.w - 1), value.y))
    }
}

/// 输入框的整个范围，以及标题行、输入行、下面留给错误和按钮的部分。
fn input_dialog_rows(screen: UiRect) -> (UiRect, UiRect, UiRect, UiRect) {
    let (popup, inner) = dialog_area(screen, INPUT_WIDTH, 5);
    let (title, rest) = inner.split_top(1);
    let (input, below) = rest.split_top(1);
    (popup, title, input, below)
}
