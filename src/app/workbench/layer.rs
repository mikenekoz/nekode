//! 编辑区上面现在盖着什么。

use super::Workbench;

/// 会盖住编辑区的东西，画在上面的排在前面。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layer {
    ConfirmDialog,
    InputDialog,
    CommandLine,
    ContextMenu,
    Picture,
    Overlay,
    /// 正在写批注。它不盖住别的，但按键归它。
    Note,
    Review,
}

impl Workbench {
    /// 最上面的是哪个；什么都没有就是编辑区和侧栏。按键、粘贴、鼠标、光标都按它来分。
    pub(super) fn top_layer(&self) -> Option<Layer> {
        let ui = &self.store.state().ui;
        let layers = [
            (Layer::ConfirmDialog, ui.confirm_dialog.is_some()),
            (Layer::InputDialog, ui.input_dialog.visible),
            (Layer::CommandLine, ui.command_line.active),
            (Layer::ContextMenu, ui.context_menu.visible),
            (Layer::Picture, self.pictures.viewing.is_some()),
            (Layer::Overlay, ui.overlay.is_visible()),
            (Layer::Note, self.is_writing_note()),
            (Layer::Review, self.review.is_open),
        ];
        layers
            .into_iter()
            .find_map(|(layer, is_shown)| is_shown.then_some(layer))
    }
}
