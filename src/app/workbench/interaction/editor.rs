use super::super::dnd_rules::{drop_intent, DropIntent};
use super::super::state::{HoverApproach, IdleHoverTarget, ScrollTarget};
use super::super::{Workbench, HOVER_TRAVEL_TIME};
use crate::app::EventResult;
use crate::core::event::{InputEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use crate::core::perf;
use crate::core::Command;
use crate::kernel::editor::{EditorTabState, OldRow, ScreenRow, TabId};
use crate::kernel::notes::{NoteAction, NoteMark};
use crate::kernel::state::ContextMenuRequest;
use crate::kernel::{Action as KernelAction, EditorAction};
use crate::models::Granularity;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::id::Id;
use crate::ui::core::input::{DragPayload, UiEvent};
use crate::ui::core::runtime::UiRuntimeOutput;
use crate::ui::core::tree::NodeKind;
use crate::views::editor::coord;
use crate::views::markdown::MarkdownDocument;
use crate::views::{
    change_button_at, compute_editor_pane_layout, hit_test_editor_mouse,
    hit_test_editor_mouse_drag, hit_test_editor_vertical_scrollbar, hit_test_search_bar,
    vertical_scrollbar_metrics, ChangeButton, EditorPaneLayout, EditorVerticalScrollbarHitResult,
    ScreenLines, SearchBarHitResult, TabRowHit, VerticalScrollbarMetrics,
};
use std::time::Instant;

/// 竖着滚一行的力气，横着滚这么多格。
const COLUMNS_PER_LINE: isize = 4;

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
            let pointer = Pos::from(event);
            let hovered = layout.v_scrollbar_area.is_some_and(|a| a.contains(pointer));
            handled |= hovered != self.interaction.editor_scrollbar_hover;
            self.interaction.editor_scrollbar_hover = hovered;
        }
        handled |= match event.kind {
            MouseEventKind::Down(MouseButton::Left) => self.press_in_editor(&layout, event),
            MouseEventKind::Down(MouseButton::Middle) => {
                let tab = self.tab_row.tab_at(Pos::from(event));
                if let Some(index) = tab {
                    self.close_tab(index);
                }
                tab.is_some()
            }
            MouseEventKind::Down(MouseButton::Right) => true,
            MouseEventKind::Drag(MouseButton::Left) => self.drag_in_editor(&layout, event),
            MouseEventKind::Up(MouseButton::Left) => {
                self.release_in_editor(ui_out);
                true
            }
            MouseEventKind::Up(MouseButton::Right) => self.open_editor_menu(&layout, ui_out),
            MouseEventKind::Moved => {
                self.hover_in_editor(&layout, event);
                false
            }
            MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => self.scroll_by_wheel(&layout, event),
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
        let area = self.frame_layout.editor_area?;
        let (pane, config) = (&editor.pane, &editor.config);
        Some(compute_editor_pane_layout(area, pane, config))
    }

    /// 界面节点 `id` 是第几个标签页。
    fn tab_of_node(&self, id: Id) -> Option<usize> {
        let NodeKind::Tab { tab_id } = self.ui_tree.node(id)?.kind else {
            return None;
        };
        let mut tabs = self.store.state().editor.pane.tabs.iter();
        tabs.position(|tab| tab.id == TabId::new(tab_id))
    }

    fn screen_lines(&self) -> Option<ScreenLines> {
        let tab = self.active_editor_tab()?;
        let outline = self.sticky_outline();
        Some(ScreenLines::new(tab, outline, &tab.viewport))
    }

    /// 内容区第 `y` 行、第 `x` 列显示的是源码的哪个位置。在图片和旧内容上时算它所在那行的开头。
    fn source_pos(&self, x: u16, y: u16) -> Option<(usize, usize)> {
        let tab = self.active_editor_tab()?;
        let ScreenRow { line: row, part } = *self.screen_lines()?.rows.get(y as usize)?;
        if part != 0 {
            return Some((row, 0));
        }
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

    fn close_tab(&mut self, index: usize) {
        self.dispatch_kernel(KernelAction::CloseTab { index });
    }

    fn press_in_editor(&mut self, layout: &EditorPaneLayout, event: &MouseEvent) -> bool {
        self.interaction.editor_scrollbar_drag = None;
        self.interaction.minimap_drag = None;
        let (x, y) = (event.column, event.row);
        let search_bar = &self.store.state().editor.pane.search_bar;

        if let Some(hit) = hit_test_search_bar(layout, search_bar, x, y) {
            self.run_command(match hit {
                SearchBarHitResult::PrevMatch => Command::FindPrev,
                SearchBarHitResult::NextMatch => Command::FindNext,
                SearchBarHitResult::Close => Command::EditorSearchBarClose,
            });
            return true;
        }
        if let Some(hit) = self.tab_row.hit(Pos::new(x, y)) {
            match hit {
                // 等松开时才切换，这样拖动标签页不会先切过去。
                TabRowHit::Title(_) => {}
                TabRowHit::Close(index) => self.close_tab(index),
                TabRowHit::Earlier => self.tab_row.page(false),
                TabRowHit::Later => self.tab_row.page(true),
            }
            return true;
        }
        if self.press_minimap(x, y)
            || self.press_scrollbar(layout, x, y)
            || self.press_note_mark(layout, x, y)
            || self.press_change(layout, x, y)
        {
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

    /// 点行号旁的批注标记，打开那条批注。
    fn press_note_mark(&mut self, layout: &EditorPaneLayout, x: u16, y: u16) -> bool {
        let gutter = layout.gutter_area;
        let is_mark_column = gutter.contains(Pos::new(x, y)) && x + 2 == gutter.right();
        let marked = || {
            let tab = self.active_editor_tab().filter(|_| is_mark_column)?;
            let screen = self.screen_lines()?;
            let row = *screen.rows.get(usize::from(y - gutter.y))?;
            let marks = tab.note_marks.iter().cloned();
            NoteMark::at(marks, row.line).filter(|_| row.part == 0)
        };
        let Some(mark) = marked() else {
            return false;
        };
        self.dispatch_note(NoteAction::Open(mark.id));
        true
    }

    /// 点行号旁的改动标记摊开旧内容；点摊开之后的按钮撤回或收起。
    fn press_change(&mut self, layout: &EditorPaneLayout, x: u16, y: u16) -> bool {
        let in_gutter = layout.gutter_area.contains(Pos::new(x, y));
        let in_text = layout.content_area.contains(Pos::new(x, y));
        let row = y.checked_sub(layout.editor_area.y).map(usize::from);
        let screen = self.screen_lines().filter(|_| in_gutter || in_text);
        let (Some(tab), Some(row), Some(screen)) = (self.active_editor_tab(), row, screen) else {
            return false;
        };
        let Some(row) = screen.rows.get(row).copied() else {
            return false;
        };
        let line = row.line;
        let content = layout.content_area;
        let content = Rect::new(content.x, y, content.w, 1);
        let action = match tab.old_row(row) {
            Some(OldRow::Header(_)) if in_text => match change_button_at(content, x) {
                Some(ChangeButton::Revert) => EditorAction::RevertChange { line },
                Some(ChangeButton::Close) => EditorAction::ToggleChange { line },
                None => return true,
            },
            _ if in_gutter && tab.hunk_at(line).is_some() => EditorAction::ToggleChange { line },
            _ => return false,
        };
        self.dispatch_editor(action);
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
            EditorAction::AddCursorAt { row, col }
        } else if let Some(toggle) = task_marker {
            toggle
        } else {
            self.dispatch_editor(EditorAction::PlaceCursor {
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
        if self.drag_minimap(event.row) {
            return true;
        }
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
        // 固定住的函数头盖着正文，不能选到它那里去。
        let sticky = self.screen_lines().map_or(0, |screen| screen.sticky);
        if let Some((row, mut col)) = self.source_pos(hit.x, hit.y.max(sticky as u16)) {
            if hit.past_right {
                let tab = self.active_editor_tab();
                col = tab.map_or(col, |tab| tab.buffer.line_grapheme_len(row));
            }
            self.dispatch_editor(EditorAction::ExtendSelection { row, col });
        }
        true
    }

    fn release_in_editor(&mut self, ui_out: &UiRuntimeOutput) {
        let scrollbar = self.interaction.editor_scrollbar_drag.take();
        let minimap = self.interaction.minimap_drag.take();
        if scrollbar.is_some() || minimap.is_some() {
            return;
        }
        let mut on_tab = false;
        for event in &ui_out.events {
            match *event {
                UiEvent::Click { id, .. } => {
                    if let Some(index) = self.tab_of_node(id) {
                        self.dispatch_editor(EditorAction::SetActiveTab { index });
                        on_tab = true;
                    }
                }
                UiEvent::Drop {
                    payload,
                    target,
                    pos,
                } => self.drop_tab(payload, target, pos),
                UiEvent::DragEnd { id, .. } => on_tab |= self.tab_of_node(id).is_some(),
                _ => {}
            }
        }
        if !on_tab {
            self.interaction.editor_mouse.stop_drag();
            self.dispatch_editor(EditorAction::EndSelectionGesture);
        }
    }

    fn drop_tab(&mut self, payload: DragPayload, target: Id, pos: Pos) {
        let DragPayload::Tab { tab_id } = payload else {
            return;
        };
        let target = self.ui_tree.node(target);
        let intent = target.and_then(|node| drop_intent(payload, node.kind));
        let Some(DropIntent::MoveTab) = intent else {
            return;
        };
        if let Some((to_index, _)) = self.tab_row.insertion(pos) {
            let tab_id = TabId::new(tab_id);
            self.dispatch_editor(EditorAction::MoveTab { tab_id, to_index });
            self.run_command(Command::FocusEditor);
        }
    }

    fn open_editor_menu(&mut self, layout: &EditorPaneLayout, ui_out: &UiRuntimeOutput) -> bool {
        let clicked = ui_out.events.iter().find_map(|event| match *event {
            UiEvent::ContextMenu { id, pos } => Some((self.ui_tree.node(id)?.kind, pos)),
            _ => None,
        });
        let Some((kind, pos)) = clicked else {
            return false;
        };
        let request = match kind {
            NodeKind::Tab { tab_id } => ContextMenuRequest::Tab {
                tab: TabId::new(tab_id),
            },
            NodeKind::TabBar => ContextMenuRequest::TabBar,
            NodeKind::EditorArea => {
                self.select_word_for_menu(layout, pos);
                ContextMenuRequest::EditorArea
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
            self.dispatch_editor(EditorAction::PlaceCursor {
                row,
                col,
                granularity: Granularity::Word,
            });
        }
    }

    /// 鼠标在悬浮窗外面动了一下，窗口要不要留着：还没进去过，而且还在那个单词上，或者正往
    /// 窗口移。半路停下来的由 [`Self::poll_stalled_hover`] 关掉。
    pub(in super::super) fn keeps_hover_for(&mut self, event: &InputEvent) -> bool {
        let InputEvent::Mouse(event) = event else {
            return false;
        };
        let popup = &self.ui.hover_popup;
        let is_shown = self.store.state().ui.hover.is_active();
        if event.kind != MouseEventKind::Moved || !is_shown || popup.is_entered {
            return false;
        }
        let at = (event.column, event.row);
        let Some(distance) = popup.viewport.distance(at) else {
            return false;
        };
        let is_on_word = self.is_on_hovered_word(at);
        let before = popup.approach;
        // 按键打开的窗口不知道鼠标原来在哪里，第一下都算靠近。
        let nearest = before.map(|before| before.distance);
        let nearest = nearest.or_else(|| popup.viewport.distance(popup.last_anchor?));
        if !is_on_word && nearest.is_some_and(|nearest| distance > nearest) {
            return false;
        }
        let now = Instant::now();
        let until = before.filter(|before| before.distance == distance);
        let until = until.and_then(|before| before.until);
        let until = until.unwrap_or(now + HOVER_TRAVEL_TIME);
        self.last_input_at = now;
        self.ui.hover_popup.approach = Some(HoverApproach {
            distance,
            until: (!is_on_word).then_some(until),
        });
        true
    }

    /// 从悬停的地方到 `(x, y)` 都是同一个单词。
    fn is_on_hovered_word(&self, (x, y): (u16, u16)) -> bool {
        let anchor = self.ui.hover_popup.last_anchor;
        let anchor = anchor.or_else(|| self.cursor_on_screen());
        let Some((start, _)) = anchor.filter(|(_, row)| *row == y) else {
            return false;
        };
        let (Some(layout), Some(tab)) = (self.editor_pane_layout(), self.active_editor_tab())
        else {
            return false;
        };
        (start.min(x)..=start.max(x)).all(|x| {
            let place = hit_test_editor_mouse(&layout, x, y);
            let place = place.and_then(|(x, y)| self.source_pos(x, y));
            place.is_some_and(|place| tab.identifier_pos_at(place).is_some())
        })
    }

    /// 鼠标离开了单词，又没有移到悬浮窗里。
    pub(in super::super) fn poll_stalled_hover(&mut self) -> bool {
        let until = self.ui.hover_popup.approach.and_then(|at| at.until);
        if until.is_none_or(|until| Instant::now() < until) {
            return false;
        }
        self.ui.hover_popup.approach = None;
        self.close_hover()
    }

    fn hover_in_editor(&mut self, layout: &EditorPaneLayout, event: &MouseEvent) {
        self.ui.hover_popup.target = hit_test_editor_mouse(layout, event.column, event.row)
            .and_then(|(x, y)| self.source_pos(x, y))
            .map(|(row, col)| IdleHoverTarget {
                row,
                col,
                anchor: (event.column, event.row),
            });
    }

    fn scroll_by_wheel(&mut self, layout: &EditorPaneLayout, event: &MouseEvent) -> bool {
        let lines = self.wheel_step();
        let (lines, columns) = match event.sideways() {
            Some(step) => (0, step * lines * COLUMNS_PER_LINE),
            None if event.kind == MouseEventKind::ScrollUp => (-lines, 0),
            None => (lines, 0),
        };

        if layout.tab_area.contains(Pos::from(event)) {
            self.tab_row.scroll_by((lines + columns).signum());
            return true;
        }
        let is_deliberate = event.modifiers.contains(KeyModifiers::SHIFT);
        if !is_deliberate && !self.scroll_axis.accepts(lines == 0, Instant::now()) {
            return false;
        }
        // 指针在补全说明上时滚的是说明，编辑器不能在它下面跟着动。
        let doc = &mut self.ui.completion_doc.viewport;
        if self.store.state().ui.completion.visible && doc.contains(event.column, event.row) {
            doc.scroll_by(lines);
            true
        } else if lines != 0 {
            self.scroll_smoothly(ScrollTarget::Editor, lines)
        } else {
            self.dispatch_editor(EditorAction::ScrollHorizontal {
                delta_columns: columns,
            })
        }
    }

    pub(super) fn scroll_editor_to(&mut self, line: usize) -> bool {
        self.scroll_editor(EditorAction::ScrollTo { line })
    }

    pub(super) fn scroll_editor_by(&mut self, delta_lines: isize) -> bool {
        self.scroll_editor(EditorAction::Scroll { delta_lines })
    }

    fn scroll_editor(&mut self, action: EditorAction) -> bool {
        let moved = self.dispatch_editor(action);
        if moved {
            self.schedule_lsp_refresh(&Command::ScrollDown, false);
        }
        moved
    }
}

/// 点在 Markdown 任务列表的 `[ ]` 上时，返回要替换的字符位置和新内容。
fn markdown_task_toggle_edit(
    tab: &EditorTabState,
    md: &MarkdownDocument,
    row: usize,
    col: usize,
) -> Option<EditorAction> {
    let rope = tab.buffer.rope();
    let task = md.task_marker(row, rope)?;
    let line_start = rope.line_to_byte(row);
    let start = rope.byte_to_char(line_start + task.range.start);
    let end = rope.byte_to_char(line_start + task.range.end);
    let clicked = tab.buffer.pos_to_char((row, col));
    if !(start..end).contains(&clicked) {
        return None;
    }
    let mark = if task.is_done { " " } else { "x" };
    Some(EditorAction::ReplaceRanges {
        tab_id: tab.id,
        edits: vec![(start + 1..end - 1, mark.to_string())],
    })
}
