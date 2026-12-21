use super::super::dnd_rules::{drop_intent, DropIntent};
use super::super::state::IdleHoverTarget;
use super::super::Workbench;
use crate::app::EventResult;
use crate::core::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use crate::core::perf;
use crate::core::Command;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::state::ContextMenuRequest;
use crate::kernel::{Action as KernelAction, EditorAction, PendingAction};
use crate::models::Granularity;
use crate::ui::core::geom::Pos;
use crate::ui::core::id::Id;
use crate::ui::core::input::{DragPayload, UiEvent};
use crate::ui::core::runtime::UiRuntimeOutput;
use crate::ui::core::tree::NodeKind;
use crate::views::editor::coord;
use crate::views::markdown::MarkdownDocument;
use crate::views::{
    compute_editor_pane_layout, hit_test_editor_mouse, hit_test_editor_mouse_drag,
    hit_test_editor_tab, hit_test_editor_vertical_scrollbar, hit_test_search_bar,
    hit_test_tab_hover, tab_insertion_index, vertical_scrollbar_metrics, EditorPaneLayout,
    EditorVerticalScrollbarHitResult, SearchBarHitResult, TabHitResult, VerticalScrollbarMetrics,
};
use std::time::Instant;

impl Workbench {
    pub(in super::super) fn handle_editor_mouse(
        &mut self,
        event: &MouseEvent,
        ui_out: &UiRuntimeOutput,
    ) -> EventResult {
        let _scope = perf::scope("input.mouse.editor");
        self.refresh_active_markdown();
        let Some(layout) = self.editor_pane_layout() else {
            return EventResult::Ignored;
        };

        let mut handled = false;
        if !matches!(event.kind, MouseEventKind::Drag(_)) {
            let pointer = Pos::new(event.column, event.row);
            let hovered = layout.v_scrollbar_area.is_some_and(|a| a.contains(pointer));
            handled |= hovered != self.interaction.editor_scrollbar_hover;
            self.interaction.editor_scrollbar_hover = hovered;
        }
        handled |= match event.kind {
            MouseEventKind::Down(MouseButton::Left) => self.press_in_editor(&layout, event),
            MouseEventKind::Down(MouseButton::Middle) => {
                let tab = self.tab_at(&layout, event);
                if let Some(index) = tab {
                    self.close_tab_or_ask(index);
                }
                tab.is_some()
            }
            MouseEventKind::Down(MouseButton::Right) => true,
            MouseEventKind::Drag(MouseButton::Left) => self.drag_in_editor(&layout, event),
            MouseEventKind::Up(MouseButton::Left) => {
                self.release_in_editor(&layout, ui_out);
                true
            }
            MouseEventKind::Up(MouseButton::Right) => self.open_editor_menu(&layout, ui_out),
            MouseEventKind::Moved => self.hover_in_editor(&layout, event),
            MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => {
                self.scroll_by_wheel(event);
                true
            }
            _ => false,
        };
        if handled {
            EventResult::Consumed
        } else {
            EventResult::Ignored
        }
    }

    pub(in super::super) fn editor_pane_layout(&self) -> Option<EditorPaneLayout> {
        let editor = &self.store.state().editor;
        let pane = editor.pane(self.active_editor_pane())?;
        let area = self.frame_layout.editor_area?;
        Some(compute_editor_pane_layout(area, pane, &editor.config))
    }

    /// 鼠标停在第几个标签页上；它会多显示一个关闭按钮，算标签位置时要算进去。
    pub(in super::super) fn hovered_tab_index(&self) -> Option<usize> {
        let (pane, index) = self.store.state().ui.hovered_tab?;
        (pane == self.active_editor_pane()).then_some(index)
    }

    fn tab_at(&self, layout: &EditorPaneLayout, event: &MouseEvent) -> Option<usize> {
        let pane = self.store.state().editor.pane(self.active_editor_pane())?;
        let hovered = self.hovered_tab_index();
        hit_test_tab_hover(layout, pane, event.column, event.row, hovered)
    }

    /// 界面节点 `id` 是哪个标签页，返回面板与序号。
    fn tab_of_node(&self, id: Id) -> Option<(usize, usize)> {
        let NodeKind::Tab { pane, tab_id } = self.ui_tree.node(id)?.kind else {
            return None;
        };
        let mut tabs = self.store.state().editor.pane(pane)?.tabs.iter();
        let index = tabs.position(|tab| tab.id == TabId::new(tab_id))?;
        Some((pane, index))
    }

    /// 内容区第 `y` 行、第 `x` 列显示的是源码的哪个位置。
    fn source_pos(&self, x: u16, y: u16) -> Option<(usize, usize)> {
        let tab = self.active_editor_tab()?;
        let viewport = &tab.viewport;
        let visible = tab.visible_lines_in_viewport(viewport.line_offset, viewport.height.max(1));
        let row = *visible.get(y as usize)?;
        let tab_size = self.store.state().editor.config.tab_size;
        let col = coord::resolve_source_col(tab, self.active_markdown(), row, x, tab_size)?;
        Some((row, col))
    }

    fn scrollbar_metrics(&self, layout: &EditorPaneLayout) -> Option<VerticalScrollbarMetrics> {
        let tab = self.active_editor_tab()?;
        vertical_scrollbar_metrics(
            layout,
            tab.buffer.len_lines().max(1),
            layout.editor_area.h as usize,
            tab.viewport.line_offset,
        )
    }

    fn close_tab_or_ask(&mut self, index: usize) {
        let pane = self.active_editor_pane();
        let pane_state = self.store.state().editor.pane(pane);
        if pane_state.is_some_and(|pane| pane.is_tab_dirty(index)) {
            self.dispatch_kernel(KernelAction::ShowConfirmDialog {
                message: "Unsaved changes. Close anyway?".to_string(),
                on_confirm: PendingAction::CloseTab { pane, index },
            });
        } else {
            self.dispatch_editor(EditorAction::CloseTabAt { pane, index });
        }
    }

    fn press_in_editor(&mut self, layout: &EditorPaneLayout, event: &MouseEvent) -> bool {
        self.interaction.editor_scrollbar_drag = None;
        let (x, y) = (event.column, event.row);
        let pane = self.store.state().editor.pane(self.active_editor_pane());
        let Some(pane) = pane else {
            return false;
        };

        if let Some(hit) = hit_test_search_bar(layout, &pane.search_bar, x, y) {
            self.run_command(match hit {
                SearchBarHitResult::PrevMatch => Command::FindPrev,
                SearchBarHitResult::NextMatch => Command::FindNext,
                SearchBarHitResult::Close => Command::EditorSearchBarClose,
            });
            return true;
        }
        if let Some(hit) = hit_test_editor_tab(layout, pane, x, y, self.hovered_tab_index()) {
            // 点标题要等松开时才切换，这样拖动标签页不会先切过去。
            if let TabHitResult::CloseButton(index) = hit {
                self.close_tab_or_ask(index);
            }
            return true;
        }
        if self.press_scrollbar(layout, x, y) {
            return true;
        }
        let Some((x, y)) = hit_test_editor_mouse(layout, x, y) else {
            return false;
        };
        if let Some(pos) = self.source_pos(x, y) {
            self.press_in_text(pos, event);
        }
        true
    }

    fn press_scrollbar(&mut self, layout: &EditorPaneLayout, x: u16, y: u16) -> bool {
        let Some(metrics) = self.scrollbar_metrics(layout) else {
            return false;
        };
        let thumb = metrics.thumb_area;
        let grab_offset = match hit_test_editor_vertical_scrollbar(layout, &metrics, x, y) {
            Some(EditorVerticalScrollbarHitResult::Thumb { .. }) => y.saturating_sub(thumb.y),
            // 点在滑块外面：滑块的中点跳到这里，接着可以拖。
            Some(EditorVerticalScrollbarHitResult::Track { .. }) => {
                let middle = thumb.h.saturating_sub(1) / 2;
                self.scroll_editor_to(metrics.line_offset_for_pointer_row(y, middle));
                middle
            }
            None => return false,
        };
        self.interaction.editor_scrollbar_drag = Some(grab_offset);
        true
    }

    fn press_in_text(&mut self, (row, col): (usize, usize), event: &MouseEvent) {
        let pane = self.active_editor_pane();
        let config = &self.store.state().editor.config;
        let granularity = self.interaction.editor_mouse.click(
            event.column,
            event.row,
            Instant::now(),
            config.click_slop,
            config.triple_click_ms,
        );

        let task_marker = self
            .active_editor_tab()
            .zip(self.active_markdown())
            .filter(|_| granularity == Granularity::Char)
            .and_then(|(tab, doc)| markdown_task_toggle_edit(tab, doc, row, col));
        let action = if event.modifiers.contains(KeyModifiers::ALT) {
            EditorAction::AddCursorAt { pane, row, col }
        } else if let Some((start_char, text)) = task_marker {
            EditorAction::ReplaceRangeChars {
                pane,
                start_char,
                end_char: start_char + 1,
                text: text.to_string(),
            }
        } else {
            self.dispatch_editor(EditorAction::PlaceCursor {
                pane,
                row,
                col,
                granularity,
            });
            return;
        };
        self.dispatch_editor(action);
        self.interaction.editor_mouse.stop_drag();
    }

    fn drag_in_editor(&mut self, layout: &EditorPaneLayout, event: &MouseEvent) -> bool {
        if let Some(grab_offset) = self.interaction.editor_scrollbar_drag {
            if let Some(metrics) = self.scrollbar_metrics(layout) {
                self.scroll_editor_to(metrics.line_offset_for_pointer_row(event.row, grab_offset));
            }
            return true;
        }
        // 从标签页开始的拖动是在挪标签页，不选文字。
        let captured = self.ui_runtime.capture();
        if captured.is_some_and(|id| self.tab_of_node(id).is_some()) {
            return true;
        }
        let Some(hit) = hit_test_editor_mouse_drag(layout, event.column, event.row) else {
            return false;
        };
        if !self.interaction.editor_mouse.dragging() {
            return true;
        }

        // 拖出上下边界时，边滚边选。
        if hit.overflow_y != 0 {
            if let Some(tab) = self.active_editor_tab() {
                let current = tab.viewport.line_offset;
                let last = (tab.buffer.len_lines().max(1))
                    .saturating_sub(tab.viewport.height.max(1))
                    .max(current);
                let target = current.saturating_add_signed(hit.overflow_y as isize);
                self.scroll_editor_to(target.min(last));
            }
        }
        if let Some((row, mut col)) = self.source_pos(hit.x, hit.y) {
            if hit.past_right {
                let tab = self.active_editor_tab();
                col = tab.map_or(col, |tab| tab.buffer.line_grapheme_len(row));
            }
            let pane = self.active_editor_pane();
            self.dispatch_editor(EditorAction::ExtendSelection { pane, row, col });
        }
        true
    }

    fn release_in_editor(&mut self, layout: &EditorPaneLayout, ui_out: &UiRuntimeOutput) {
        if self.interaction.editor_scrollbar_drag.take().is_some() {
            return;
        }
        let mut on_tab = false;
        for event in &ui_out.events {
            match *event {
                UiEvent::Click { id, .. } => {
                    if let Some((pane, index)) = self.tab_of_node(id) {
                        self.dispatch_editor(EditorAction::SetActiveTab { pane, index });
                        on_tab = true;
                    }
                }
                UiEvent::Drop {
                    payload,
                    target,
                    pos,
                } => self.drop_tab(layout, payload, target, pos),
                UiEvent::DragEnd { id, .. } => on_tab |= self.tab_of_node(id).is_some(),
                _ => {}
            }
        }
        if !on_tab {
            self.interaction.editor_mouse.stop_drag();
            let pane = self.active_editor_pane();
            self.dispatch_editor(EditorAction::EndSelectionGesture { pane });
        }
    }

    fn drop_tab(&mut self, layout: &EditorPaneLayout, payload: DragPayload, target: Id, pos: Pos) {
        let DragPayload::Tab { tab_id } = payload else {
            return;
        };
        let target = self.ui_tree.node(target);
        let intent = target.and_then(|node| drop_intent(payload, node.kind));
        let Some(DropIntent::MoveTab { to_pane: pane }) = intent else {
            return;
        };
        let hovered = self.hovered_tab_index();
        let pane_state = self.store.state().editor.pane(pane);
        let to_index =
            pane_state.and_then(|state| tab_insertion_index(layout, state, pos.x, pos.y, hovered));
        if let Some(to_index) = to_index {
            let tab_id = TabId::new(tab_id);
            self.dispatch_editor(EditorAction::MoveTab {
                pane,
                tab_id,
                to_index,
            });
            self.run_command(Command::FocusEditor);
        }
    }

    fn open_editor_menu(&mut self, layout: &EditorPaneLayout, ui_out: &UiRuntimeOutput) -> bool {
        let clicked = ui_out.events.iter().find_map(|event| match *event {
            UiEvent::ContextMenu { id, pos } => Some((id, self.ui_tree.node(id)?.kind, pos)),
            _ => None,
        });
        let Some((id, kind, pos)) = clicked else {
            return false;
        };
        let request = match kind {
            NodeKind::Tab { .. } => match self.tab_of_node(id) {
                Some((pane, index)) => ContextMenuRequest::Tab { pane, index },
                None => return false,
            },
            NodeKind::TabBar { pane } => ContextMenuRequest::TabBar { pane },
            NodeKind::EditorArea { pane } => {
                self.select_word_for_menu(layout, pos);
                ContextMenuRequest::EditorArea { pane }
            }
            _ => return false,
        };
        self.dispatch_kernel(KernelAction::ContextMenuOpen {
            request,
            x: pos.x,
            y: pos.y,
        });
        true
    }

    /// 右键菜单作用于光标处的词；点在已有的选区里面时保留选区。
    fn select_word_for_menu(&mut self, layout: &EditorPaneLayout, pointer: Pos) {
        let clicked = hit_test_editor_mouse(layout, pointer.x, pointer.y)
            .and_then(|(x, y)| self.source_pos(x, y));
        let Some((row, col)) = clicked else {
            return;
        };
        let selection = self.active_editor_tab().and_then(|t| t.buffer.selection());
        if !selection.is_some_and(|sel| !sel.is_empty() && sel.contains((row, col))) {
            let pane = self.active_editor_pane();
            self.dispatch_editor(EditorAction::PlaceCursor {
                pane,
                row,
                col,
                granularity: Granularity::Word,
            });
        }
    }

    fn hover_in_editor(&mut self, layout: &EditorPaneLayout, event: &MouseEvent) -> bool {
        let pane = self.active_editor_pane();
        self.ui.hover_popup.target = hit_test_editor_mouse(layout, event.column, event.row)
            .and_then(|(x, y)| self.source_pos(x, y))
            .map(|(row, col)| IdleHoverTarget {
                pane,
                row,
                col,
                anchor: (event.column, event.row),
            });
        self.dispatch_kernel(match self.tab_at(layout, event) {
            Some(index) => KernelAction::SetHoveredTab { pane, index },
            None => KernelAction::ClearHoveredTab,
        })
    }

    fn scroll_by_wheel(&mut self, event: &MouseEvent) {
        let config = &self.store.state().editor.config;
        let lines = config.scroll_step().max(1) as isize;
        let columns = lines * config.tab_size.max(1) as isize;
        let sideways = event.modifiers.contains(KeyModifiers::SHIFT);
        let (lines, columns) = match event.kind {
            MouseEventKind::ScrollUp if !sideways => (-lines, 0),
            MouseEventKind::ScrollDown if !sideways => (lines, 0),
            MouseEventKind::ScrollUp | MouseEventKind::ScrollLeft => (0, -columns),
            _ => (0, columns),
        };

        // 指针在补全说明上时滚的是说明，编辑器不能在它下面跟着动。
        let doc = &mut self.ui.completion_doc.viewport;
        if self.store.state().ui.completion.visible && doc.contains(event.column, event.row) {
            doc.scroll_by(lines);
        } else if lines != 0 {
            self.scroll_editor_by(lines);
        } else {
            self.dispatch_editor(EditorAction::ScrollHorizontal {
                pane: self.active_editor_pane(),
                delta_columns: columns,
            });
        }
    }

    fn scroll_editor_to(&mut self, line_offset: usize) {
        if let Some(tab) = self.active_editor_tab() {
            self.scroll_editor_by(line_offset as isize - tab.viewport.line_offset as isize);
        }
    }

    fn scroll_editor_by(&mut self, delta_lines: isize) {
        let pane = self.active_editor_pane();
        if self.dispatch_editor(EditorAction::Scroll { pane, delta_lines }) {
            self.schedule_lsp_refresh(&Command::ScrollDown);
        }
    }
}

/// 点在 Markdown 任务列表的 `[ ]` 上时，返回要替换的字符位置和新内容。
fn markdown_task_toggle_edit(
    tab: &EditorTabState,
    md: &MarkdownDocument,
    row: usize,
    col: usize,
) -> Option<(usize, &'static str)> {
    let rope = tab.buffer.rope();
    let marker = md.task_marker(row, rope)?;
    let line_start = rope.line_to_byte(row);
    let start = rope.byte_to_char(line_start + marker.source_start);
    let end = rope.byte_to_char(line_start + marker.source_end);
    let clicked = rope.line_to_char(row) + col;
    if !(start..end).contains(&clicked) {
        return None;
    }
    Some((start + 1, if marker.checked { " " } else { "x" }))
}
