use super::super::state::{CompletionDocKey, CompletionDocState};
use super::super::Workbench;
use crate::kernel::editor::EditorPaneState;
use crate::kernel::language::adapter::expand_snippet;
use crate::ui::backend::Backend;
use crate::ui::core::geom::Pos;
use crate::ui::core::geom::Rect as UiRect;
use crate::ui::core::id::IdPath;
use crate::ui::core::layout::Insets;
use crate::ui::core::painter::Painter;
use crate::ui::core::style::Style as UiStyle;
use crate::ui::core::tree::{Node, NodeKind, Sense};
use crate::views::doc;
use crate::views::editor::markdown::MarkdownDocument;
use crate::views::{
    compute_editor_pane_layout, compute_pane_rects, compute_tab_row_layout, cursor_position_editor,
    paint_editor_pane, EditorPaneLayout, EditorPaneRenderOptions, TransientRowHighlight,
};
use unicode_width::UnicodeWidthStr;

pub(super) const MAX_DOC_RENDER_LINES: usize = doc::MAX_RENDER_LINES;

impl Workbench {
    pub(super) fn paint_hover_popup(&mut self, painter: &mut Painter, area: UiRect) {
        self.ui.hover_popup.viewport.hide();

        let Some(text) = self.store.state().ui.hover.display_text() else {
            self.ui.hover_popup.viewport.scroll_to_top();
            self.ui.hover_popup.render_cache.clear();
            return;
        };

        let active_pane = self.store.state().ui.editor_layout.active_pane;
        let pane_area = match self.frame_layout.editor.outer_areas.get(active_pane) {
            Some(area) => *area,
            None => return,
        };
        let Some(pane_state) = self.store.state().editor.pane(active_pane) else {
            return;
        };
        let tab_size = self.store.state().editor.config.tab_size;
        let layout = {
            let config = &self.store.state().editor.config;
            compute_editor_pane_layout(pane_area, pane_state, config)
        };
        let (cx, cy) = if let Some((x, y)) = self.ui.hover_popup.last_anchor {
            (x, y)
        } else {
            let config = &self.store.state().editor.config;
            let Some((cx, cy)) = cursor_position_editor(&layout, pane_state, config) else {
                return;
            };
            (cx, cy)
        };

        if area.is_empty() {
            return;
        }

        if area.w < 3 || area.h < 3 {
            return;
        }

        let (inner_w, rendered, cache_hit) = {
            let natural_w = doc::natural_width_with_tab_size(text.as_str(), tab_size);
            let max_inner_w = area.w.saturating_sub(2).max(1);
            let inner_w = (natural_w.min(u16::MAX as usize) as u16)
                .clamp(1, 120)
                .min(max_inner_w);
            let (_, rendered, hit) = self.ui.hover_popup.render_cache.get_or_render(
                text.as_str(),
                inner_w,
                MAX_DOC_RENDER_LINES,
            );
            (inner_w, rendered, hit)
        };

        let total_lines = rendered.len();
        if !cache_hit {
            self.ui.hover_popup.viewport.scroll_to_top();
        }

        let desired_width = inner_w.saturating_add(2).max(3);

        // Allow a generous popup height; content beyond the viewport is scrollable.
        let max_height = (area.h * 2 / 3).max(5).min(area.h);
        if max_height < 3 {
            return;
        }
        let desired_height = total_lines.saturating_add(2).min(u16::MAX as usize).max(3) as u16;
        let height = desired_height.min(max_height);
        let width = desired_width.min(area.w).max(3);

        let right = area.right();
        let mut x = cx;
        if x.saturating_add(width) > right {
            x = right.saturating_sub(width);
        }
        if x < area.x {
            x = area.x;
        }
        let below = cy.saturating_add(1);
        let bottom = area.bottom();
        let avail_below = bottom.saturating_sub(below);
        let avail_above = cy.saturating_sub(area.y);
        let can_below = avail_below >= 3;
        let can_above = avail_above >= 3;
        let place_below = match (can_below, can_above) {
            (true, true) => avail_below >= avail_above,
            (true, false) => true,
            (false, true) => false,
            (false, false) => return,
        };
        let avail_h = if place_below {
            avail_below
        } else {
            avail_above
        };
        let height = height.min(avail_h);

        let mut y = if place_below {
            below
        } else {
            cy.saturating_sub(height)
        };
        if y < area.y {
            y = area.y;
        }
        if y.saturating_add(height) > area.bottom() {
            y = area.bottom().saturating_sub(height);
        }

        let popup_area = UiRect::new(x, y, width, height);

        let base_style = UiStyle::default()
            .bg(self.theme.core.popup_bg)
            .fg(self.theme.core.palette_fg);
        painter.fill_rect(popup_area, base_style);

        let inner = popup_area.inset(Insets::all(1));
        if inner.is_empty() {
            return;
        }

        let viewport = &mut self.ui.hover_popup.viewport;
        let first_line = viewport.show(popup_area, inner.h, total_lines);
        doc::paint_doc_lines(
            painter,
            inner,
            rendered.as_slice(),
            &self.theme.core,
            base_style,
            first_line,
            tab_size,
        );
    }

    pub(super) fn paint_signature_help_popup(&self, painter: &mut Painter, area: UiRect) {
        let signature_help = &self.store.state().ui.signature_help;
        let Some(text) = signature_help.display_text() else {
            return;
        };

        let active_pane = self.store.state().ui.editor_layout.active_pane;
        let pane_area = match self.frame_layout.editor.outer_areas.get(active_pane) {
            Some(area) => *area,
            None => return,
        };
        let Some(pane_state) = self.store.state().editor.pane(active_pane) else {
            return;
        };
        let config = &self.store.state().editor.config;
        let layout = compute_editor_pane_layout(pane_area, pane_state, config);
        let Some((cx, cy)) = cursor_position_editor(&layout, pane_state, config) else {
            return;
        };

        let mut lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            return;
        }
        if lines.len() > 4 {
            lines.truncate(4);
        }

        if area.is_empty() {
            return;
        }

        let max_line_width = lines
            .iter()
            .map(|line| UnicodeWidthStr::width(*line))
            .max()
            .unwrap_or(1);

        let desired_width = max_line_width.saturating_add(2);
        let desired_height = lines.len().saturating_add(2);

        let width = desired_width.max(8).min(area.w as usize).max(1) as u16;
        let height = desired_height.max(3).min(area.h as usize).max(1) as u16;

        let right = area.right();
        let mut x = cx;
        if x.saturating_add(width) > right {
            x = right.saturating_sub(width);
        }

        let below = cy.saturating_add(1);
        let bottom = area.bottom();
        let prefer_above = self.store.state().ui.completion.visible;
        let mut y = if prefer_above {
            let above = cy.saturating_sub(height);
            if cy >= height && above >= area.y {
                above
            } else if below.saturating_add(height) <= bottom {
                below
            } else {
                area.y
            }
        } else if below.saturating_add(height) <= bottom {
            below
        } else {
            cy.saturating_sub(height)
        };
        if y < area.y {
            y = area.y;
        }

        let popup_area = UiRect::new(x, y, width, height);
        let base_style = UiStyle::default()
            .bg(self.theme.core.popup_bg)
            .fg(self.theme.core.palette_fg);
        painter.fill_rect(popup_area, base_style);

        let inner = popup_area.inset(Insets::all(1));
        if inner.is_empty() {
            return;
        }

        let wrapped = wrap_lines(&lines, inner.w, inner.h as usize);
        let text_style = UiStyle::default().fg(self.theme.core.palette_fg);
        for (idx, line) in wrapped.into_iter().enumerate() {
            let y = inner.y.saturating_add(idx.min(u16::MAX as usize) as u16);
            if y >= inner.bottom() {
                break;
            }
            let row_clip = UiRect::new(inner.x, y, inner.w, 1);
            painter.text_clipped(Pos::new(inner.x, y), line, text_style, row_clip);
        }
    }

    pub(super) fn paint_completion_popup(&mut self, painter: &mut Painter, area: UiRect) {
        self.ui.completion_doc.viewport.hide();

        let completion = &self.store.state().ui.completion;
        if !completion.visible || completion.visible_len() == 0 {
            self.ui.completion_doc = CompletionDocState::default();
            return;
        }

        let active_pane = self.store.state().ui.editor_layout.active_pane;
        let pane = completion
            .request
            .as_ref()
            .map(|req| req.pane)
            .unwrap_or(active_pane);
        let pane_area = match self
            .frame_layout
            .editor
            .outer_areas
            .get(pane)
            .or_else(|| self.frame_layout.editor.outer_areas.get(active_pane))
        {
            Some(area) => *area,
            None => return,
        };
        let Some(pane_state) = self.store.state().editor.pane(pane) else {
            return;
        };
        let tab_size = self.store.state().editor.config.tab_size;
        let layout = {
            let config = &self.store.state().editor.config;
            compute_editor_pane_layout(pane_area, pane_state, config)
        };
        let config = &self.store.state().editor.config;
        let Some((cx, cy)) = cursor_position_editor(&layout, pane_state, config) else {
            return;
        };

        let max_items = 8usize;
        let selected = completion
            .selected
            .min(completion.visible_len().saturating_sub(1));
        let mut start = 0usize;
        if selected >= max_items {
            start = selected + 1 - max_items;
        }
        let end = (start + max_items).min(completion.visible_len());

        let mut rows = Vec::with_capacity(end.saturating_sub(start));
        let mut max_inner_width = 1usize;
        for i in start..end {
            let Some(item) = completion.visible_item(i) else {
                continue;
            };
            let is_selected = i == selected;
            let marker = if is_selected { ">" } else { " " };

            let text = item.label.as_str();
            let mut detail = String::new();
            if let Some(d) = item.detail.as_deref() {
                if !d.trim().is_empty() {
                    detail = d.to_string();
                }
            }
            // When detail is empty and insert_text differs from label, show
            // a simplified insert_text so the user can distinguish items with
            // the same label (e.g. Java's two "class" completions).
            if detail.is_empty() && item.commit.insert.text != text {
                let expanded = expand_snippet(&item.commit.insert.text).text;
                let preview = expanded.split_whitespace().collect::<Vec<_>>().join(" ");
                if preview != text {
                    detail = preview;
                }
            }

            let width = if detail.is_empty() {
                UnicodeWidthStr::width(text)
            } else {
                UnicodeWidthStr::width(text)
                    .saturating_add(1 + UnicodeWidthStr::width(detail.as_str()))
            };
            // marker + space + text + optional (space + detail)
            let inner_w = 2usize.saturating_add(width);
            max_inner_width = max_inner_width.max(inner_w);
            rows.push((is_selected, marker, text.to_string(), detail));
        }

        if area.is_empty() {
            return;
        }

        let desired_width = max_inner_width;
        let desired_height = rows.len();

        let width = desired_width.max(6).min(area.w as usize).max(1) as u16;
        let height = desired_height.max(1).min(area.h as usize).max(1) as u16;

        let right = area.right();
        let mut x = cx;
        if x.saturating_add(width) > right {
            x = right.saturating_sub(width);
        }
        let below = cy.saturating_add(1);
        let bottom = area.bottom();
        let mut y = if below.saturating_add(height) <= bottom {
            below
        } else {
            cy.saturating_sub(height)
        };
        if y < area.y {
            y = area.y;
        }

        let popup_area = UiRect::new(x, y, width, height);
        let base_style = UiStyle::default()
            .bg(self.theme.core.popup_bg)
            .fg(self.theme.core.palette_fg);
        painter.fill_rect(popup_area, base_style);

        let inner = popup_area;
        if inner.is_empty() {
            return;
        }

        let selected_bg = UiStyle::default().bg(self.theme.core.palette_selected_bg);
        let marker_selected = UiStyle::default()
            .fg(self.theme.core.focus_border)
            .bg(self.theme.core.palette_selected_bg);
        let marker_normal = UiStyle::default()
            .fg(self.theme.core.palette_muted_fg)
            .bg(self.theme.core.popup_bg);
        let label_style_normal = UiStyle::default()
            .fg(self.theme.core.palette_fg)
            .bg(self.theme.core.popup_bg);
        let label_style_selected = UiStyle::default()
            .fg(self.theme.core.palette_fg)
            .bg(self.theme.core.palette_selected_bg);
        let detail_style_normal = UiStyle::default()
            .fg(self.theme.core.palette_muted_fg)
            .bg(self.theme.core.popup_bg);
        let detail_style_selected = UiStyle::default()
            .fg(self.theme.core.palette_muted_fg)
            .bg(self.theme.core.palette_selected_bg);

        for (idx, (is_selected, marker, label, detail)) in rows.into_iter().enumerate() {
            let y = inner.y.saturating_add(idx.min(u16::MAX as usize) as u16);
            if y >= inner.bottom() {
                break;
            }
            let row_area = UiRect::new(inner.x, y, inner.w, 1);
            painter.fill_rect(row_area, base_style);
            if is_selected {
                painter.fill_rect(row_area, selected_bg);
            }

            let (label_style, detail_style) = if is_selected {
                (label_style_selected, detail_style_selected)
            } else {
                (label_style_normal, detail_style_normal)
            };

            let mut x = inner.x;
            let marker_style = if is_selected {
                marker_selected
            } else {
                marker_normal
            };
            painter.text_clipped(Pos::new(x, y), marker, marker_style, row_area);
            x = x.saturating_add(1);
            painter.text_clipped(
                Pos::new(x, y),
                " ",
                if is_selected { selected_bg } else { base_style },
                row_area,
            );
            x = x.saturating_add(1);
            let label_w = label.width().min(u16::MAX as usize) as u16;
            painter.text_clipped(Pos::new(x, y), label, label_style, row_area);
            x = x.saturating_add(label_w);
            if !detail.trim().is_empty() {
                painter.text_clipped(
                    Pos::new(x, y),
                    " ",
                    if is_selected { selected_bg } else { base_style },
                    row_area,
                );
                x = x.saturating_add(1);
                painter.text_clipped(Pos::new(x, y), detail, detail_style, row_area);
            }
        }

        let doc_key = completion.request.as_ref().map(|req| CompletionDocKey {
            pane: req.pane,
            path: req.path.clone(),
            version: req.version,
            selected,
        });
        if self.ui.completion_doc.key.as_ref() != doc_key.as_ref() {
            self.ui.completion_doc.viewport.scroll_to_top();
            self.ui.completion_doc.render_cache.clear();
        }
        self.ui.completion_doc.key = doc_key;

        // Documentation panel (Helix-like): show docs for the currently selected item.
        let doc_text = completion.visible_item(selected).and_then(|item| {
            item.documentation
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item.detail.as_deref().filter(|s| !s.trim().is_empty()))
        });

        if let Some(doc_text) = doc_text {
            let natural_w = doc::natural_width_with_tab_size(doc_text, tab_size);

            let Some(max_area) = completion_doc_area(area, popup_area, cy, 30) else {
                return;
            };
            if max_area.w < 3 || max_area.h < 3 {
                return;
            }

            // 放在补全列表右边时，先留出一列分隔线。
            let mut doc_area = max_area;
            let beside = max_area.x == popup_area.right();
            if beside {
                let sep_style = UiStyle::default()
                    .fg(self.theme.core.separator)
                    .bg(self.theme.core.popup_bg);
                let (separator, rest) = max_area.split_left(1);
                painter.vline(
                    Pos::new(separator.x, separator.y),
                    separator.h,
                    '│',
                    sep_style,
                );
                doc_area = rest;
            }

            // 只占内容需要的宽高；太长就滚动，不占满整个屏幕。
            let inner_w = (natural_w.min(u16::MAX as usize) as u16)
                .clamp(1, 120)
                .min(doc_area.w);
            let (_, rendered, _) = self.ui.completion_doc.render_cache.get_or_render(
                doc_text,
                inner_w,
                MAX_DOC_RENDER_LINES,
            );
            let total_lines = rendered.len();
            doc_area.w = inner_w;
            doc_area.h = (total_lines.max(1).min(doc_area.h as usize)) as u16;
            if !beside {
                // 上下放时与补全列表左对齐。
                let max_x = area.right().saturating_sub(doc_area.w);
                doc_area.x = popup_area.x.min(max_x).max(area.x);
            }

            painter.fill_rect(doc_area, base_style);
            let viewport = &mut self.ui.completion_doc.viewport;
            let first_line = viewport.show(doc_area, doc_area.h, total_lines);
            doc::paint_doc_lines(
                painter,
                doc_area,
                rendered.as_slice(),
                &self.theme.core,
                base_style,
                first_line,
                tab_size,
            );
        } else {
            self.ui.completion_doc.render_cache.clear();
        }
    }

    fn draw_editor_pane(
        &self,
        backend: &mut dyn Backend,
        pane: usize,
        layout: &EditorPaneLayout,
        pane_state: &EditorPaneState,
        markdown: Option<&MarkdownDocument>,
        mut options: EditorPaneRenderOptions,
    ) {
        let mut painter = Painter::new();
        let config = &self.store.state().editor.config;
        options.show_vertical_scrollbar = self.show_editor_vertical_scrollbar(pane, layout);
        paint_editor_pane(
            &mut painter,
            layout,
            pane_state,
            config,
            &self.theme.core,
            options,
            markdown,
        );

        backend.draw(layout.area, painter.cmds());
    }

    fn show_editor_vertical_scrollbar(&self, pane: usize, layout: &EditorPaneLayout) -> bool {
        if layout.v_scrollbar_area.is_none() {
            return false;
        }

        if self
            .interaction
            .editor_scrollbar_drag
            .is_some_and(|drag| drag.pane == pane)
        {
            return true;
        }

        self.store.state().ui.focus == crate::kernel::FocusTarget::Editor
            && self.interaction.editor_scrollbar_hover == Some(pane)
    }

    fn definition_jump_row_highlight_for_pane(&self, pane: usize) -> Option<TransientRowHighlight> {
        let highlight = self.definition_jump_highlight?;
        if highlight.pane != pane {
            return None;
        }

        let tab_id = self
            .store
            .state()
            .editor
            .pane(pane)
            .and_then(|pane_state| pane_state.active_tab())
            .map(|tab| tab.id)?;
        if tab_id != highlight.tab_id {
            return None;
        }

        let elapsed = highlight.started_at.elapsed();
        if elapsed >= super::super::DEFINITION_JUMP_HIGHLIGHT_DURATION {
            return None;
        }

        Some(TransientRowHighlight { row: highlight.row })
    }

    pub(super) fn render_editor_panes(&mut self, backend: &mut dyn Backend, area: UiRect) {
        let rects = compute_pane_rects(area);

        // 帧布局契约：几何一次性前置写入，render 与 interaction 共享同一份。
        self.frame_layout.editor.outer_areas.clear();
        self.frame_layout
            .editor
            .outer_areas
            .extend_from_slice(&rects.outer);
        self.frame_layout.editor.inner_areas.clear();
        self.frame_layout
            .editor
            .inner_areas
            .extend_from_slice(&rects.inner);

        self.render_cache
            .viewport
            .editor_content_sizes
            .resize_with(1, || (0, 0));
        self.render_cache
            .viewport
            .applied_editor_content_sizes
            .resize_with(1, || (0, 0));

        // 单编辑区：仅一个 pane。
        self.render_one_editor_pane(backend, 0, rects.inner[0]);
    }

    /// 渲染单个 editor pane：计算内部布局、同步 viewport、注册节点并绘制。
    /// pane 状态缺失时直接中止。
    fn render_one_editor_pane(&mut self, backend: &mut dyn Backend, pane: usize, inner: UiRect) {
        let layout = {
            let Some(pane_state) = self.store.state().editor.pane(pane) else {
                return;
            };
            let config = &self.store.state().editor.config;
            compute_editor_pane_layout(inner, pane_state, config)
        };
        self.sync_editor_viewport_size(pane, &layout);
        let md_tab_id = self.ensure_markdown_view_for_active_tab(pane);
        let hovered_tab = self
            .store
            .state()
            .ui
            .hovered_tab
            .filter(|(hp, _)| *hp == pane)
            .map(|(_, i)| i);
        if let Some(pane_state) = self.store.state().editor.pane(pane) {
            push_editor_area_node(&mut self.ui_tree, pane, &layout);
            push_editor_tab_nodes(&mut self.ui_tree, pane, &layout, pane_state, hovered_tab);
            let options = EditorPaneRenderOptions {
                hovered_tab,
                show_vertical_scrollbar: false,
                transient_row_highlight: self.definition_jump_row_highlight_for_pane(pane),
            };
            let markdown = md_tab_id.and_then(|tab_id| self.markdown_doc_for_tab(tab_id));
            let no_tabs = pane_state.tabs.is_empty();
            self.draw_editor_pane(backend, pane, &layout, pane_state, markdown, options);
            if let Some(row) = layout.breadcrumb_area {
                let mut painter = Painter::new();
                self.paint_breadcrumbs(&mut painter, row);
                backend.draw(row, painter.cmds());
            }
            if no_tabs {
                let mut painter = Painter::new();
                self.paint_start_page(&mut painter, layout.editor_area);
                backend.draw(layout.editor_area, painter.cmds());
            }
        }
    }
}

fn wrap_lines(lines: &[&str], width: u16, max_lines: usize) -> Vec<String> {
    if width == 0 || max_lines == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for line in lines {
        let mut s = line.trim();
        while !s.is_empty() && out.len() < max_lines {
            let end = crate::core::text_window::truncate_to_width(s, width as usize);
            if end == 0 {
                break;
            }
            out.push(s[..end].to_string());
            s = s[end..].trim_start();
        }
        if out.len() >= max_lines {
            break;
        }
    }
    out
}

fn completion_doc_area(
    screen: UiRect,
    popup: UiRect,
    cursor_y: u16,
    side_threshold: u16,
) -> Option<UiRect> {
    if screen.is_empty() || popup.is_empty() {
        return None;
    }

    let right_avail = screen.right().saturating_sub(popup.right());
    if right_avail > side_threshold {
        let x = popup.right();
        let y = popup.y;
        let w = right_avail;
        // Keep the doc panel bounded to the completion popup height (Helix-like). Long docs are
        // scrollable; we don't want the popup to take over the whole screen.
        let h = popup.h;
        let area = UiRect::new(x, y, w, h);
        return (!area.is_empty()).then_some(area);
    }

    let top = screen.y;
    let bottom = screen.bottom();
    let popup_top = popup.y;
    let popup_bottom = popup.bottom();

    // Documentation should not cover the cursor or the completion popup.
    let avail_above = cursor_y
        .min(popup_top)
        .saturating_sub(top)
        .saturating_sub(1);
    let avail_below = bottom
        .saturating_sub(cursor_y.max(popup_bottom))
        .saturating_sub(1);

    let place_below = avail_below >= avail_above;
    let avail_h = if place_below {
        avail_below
    } else {
        avail_above
    };

    if avail_h <= 1 {
        return None;
    }

    let h = avail_h.min(15);
    let y = if place_below {
        bottom.saturating_sub(avail_below)
    } else {
        // Anchor the doc panel to the completion popup/cursor instead of sticking to the top of
        // the screen when there is extra space.
        top.saturating_add(avail_above).saturating_sub(h)
    };
    let area = UiRect::new(screen.x, y, screen.w, h);
    (!area.is_empty()).then_some(area)
}

fn push_editor_area_node(
    ui_tree: &mut crate::ui::core::tree::UiTree,
    pane: usize,
    layout: &EditorPaneLayout,
) {
    let area = layout.area;
    if area.is_empty() {
        return;
    }

    let id = IdPath::root("workbench")
        .push_str("editor_area")
        .push_u64(pane as u64)
        .finish();
    ui_tree.push(Node {
        id,
        rect: area,
        layer: 0,
        z: 0,
        sense: Sense::DROP_TARGET | Sense::CONTEXT_MENU,
        kind: NodeKind::EditorArea { pane },
    });
}

fn push_editor_tab_nodes(
    ui_tree: &mut crate::ui::core::tree::UiTree,
    pane: usize,
    layout: &EditorPaneLayout,
    pane_state: &EditorPaneState,
    hovered_tab: Option<usize>,
) {
    let area = layout.tab_area;
    if area.is_empty() {
        return;
    }

    // Tab bar drop target (needed for cross-pane tab moves).
    let tabbar_id = IdPath::root("workbench")
        .push_str("tabbar")
        .push_u64(pane as u64)
        .finish();
    ui_tree.push(Node {
        id: tabbar_id,
        rect: area,
        layer: 0,
        z: 0,
        sense: Sense::DROP_TARGET | Sense::CONTEXT_MENU,
        kind: NodeKind::TabBar { pane },
    });

    let row_layout = compute_tab_row_layout(area, pane_state, hovered_tab);
    for slot in row_layout.slots {
        let Some(tab) = pane_state.tabs.get(slot.index) else {
            continue;
        };
        if slot.hit_end <= slot.start {
            continue;
        }

        let node_id = IdPath::root("workbench")
            .push_str("tab")
            .push_u64(pane as u64)
            .push_u64(tab.id.raw())
            .finish();
        ui_tree.push(Node {
            id: node_id,
            rect: UiRect::new(slot.start, area.y, slot.hit_end - slot.start, area.h),
            layer: 0,
            z: 0,
            sense: Sense::CLICK | Sense::DRAG_SOURCE | Sense::CONTEXT_MENU,
            kind: NodeKind::Tab {
                pane,
                tab_id: tab.id.raw(),
            },
        });
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/editor.rs"]
mod tests;
