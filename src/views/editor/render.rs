use crate::core::text_window;
use crate::kernel::editor::{
    cursor_display_x_abs, EditorPaneState, EditorTabState, HighlightKind, HighlightSpan,
    SearchBarField, SearchBarMode, SearchBarState,
};
use crate::kernel::services::ports::{EditorConfig, Match};
use crate::models::{cursor_set, slice_to_cow};
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::doc::{self, DocLine, DocSpan, DocSpanKind};
use crate::views::markdown::{self, MarkdownDocument};
use crate::views::severity_color;
use memchr::memchr;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::diagnostics::{paint_diagnostic_message, LineDiagnostics};
use super::layout::{vertical_scrollbar_metrics, EditorPaneLayout, VerticalScrollbarMetrics};
use super::search_bar_layout::{
    search_bar_match_info, search_bar_nav_origin, windowed_search_text, SEARCH_NAV_BUTTONS_WIDTH,
};
use super::tab_row::{compute_tab_row_layout, ellipsize_title};

// U+250A "BOX DRAWINGS LIGHT QUADRUPLE DASH VERTICAL" keeps guides subtle.
const INDENT_GUIDE_SYMBOL: &str = "\u{250A}";

/// Width of the search bar navigation buttons: " ▲ ▼ ✕"
const SEARCH_NAV_BUTTONS: &str = " \u{25B2} \u{25BC} \u{2715}";
/// 活动标签左缘的强调竖条。
const ACTIVE_TAB_BAR: char = '\u{258E}';
const V_SCROLL_TRACK_SYMBOL: char = '│';
const V_SCROLL_THUMB_SYMBOL: char = '█';

#[derive(Debug, Clone, Copy, Default)]
pub struct TransientRowHighlight {
    pub row: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EditorPaneRenderOptions {
    pub hovered_tab: Option<usize>,
    pub show_vertical_scrollbar: bool,
    pub transient_row_highlight: Option<TransientRowHighlight>,
}

pub fn paint_editor_pane(
    painter: &mut Painter,
    layout: &EditorPaneLayout,
    pane: &EditorPaneState,
    config: &EditorConfig,
    theme: &Theme,
    options: EditorPaneRenderOptions,
    markdown: Option<&MarkdownDocument>,
) {
    if layout.area.is_empty() {
        return;
    }

    paint_tabs(painter, layout.tab_area, pane, theme, options.hovered_tab);

    if let Some(search_area) = layout.search_area {
        paint_search_bar(painter, search_area, &pane.search_bar, theme);
    }

    paint_editor_body(painter, layout, pane, config, theme, options, markdown);
}

pub fn cursor_position_editor(
    layout: &EditorPaneLayout,
    pane: &EditorPaneState,
    config: &EditorConfig,
) -> Option<(u16, u16)> {
    if pane.search_bar.visible {
        let area = layout.search_area?;
        return cursor_position_search_bar(area, &pane.search_bar);
    }

    let tab = pane.active_tab()?;
    let (row, _col) = tab.buffer.cursor();
    let (line_offset, horiz_offset) = effective_viewport(tab, layout, config);

    if layout.content_area.is_empty() {
        return None;
    }

    let height = (layout.editor_area.h as usize).max(1);
    let visible_lines = tab.visible_lines_in_viewport(line_offset, height);
    let screen_row = visible_lines.iter().position(|&line| line == row)?;

    let cursor_x_abs = cursor_display_x_abs(&tab.buffer, config.tab_size);
    let cursor_x_rel = cursor_x_abs.saturating_sub(horiz_offset);

    let x = layout
        .content_area
        .x
        .saturating_add(cursor_x_rel.min(layout.content_area.w.saturating_sub(1) as u32) as u16);
    let y = layout
        .content_area
        .y
        .saturating_add(screen_row.min(u16::MAX as usize) as u16);

    Some((x, y))
}

fn effective_viewport(
    tab: &EditorTabState,
    layout: &EditorPaneLayout,
    config: &EditorConfig,
) -> (usize, u32) {
    let mut line_offset = tab.viewport.line_offset;
    let mut horiz_offset = tab.viewport.horiz_offset;

    if !tab.viewport.follow_cursor || layout.editor_area.h == 0 || layout.content_area.w == 0 {
        return (line_offset, horiz_offset);
    }

    let (row, _) = tab.buffer.cursor();
    let height = (layout.editor_area.h as usize).max(1);
    if row < line_offset {
        line_offset = row;
    } else if row >= line_offset + height {
        line_offset = row.saturating_sub(height.saturating_sub(1));
    }

    let cursor_x = cursor_display_x_abs(&tab.buffer, config.tab_size);
    let width = layout.content_area.w.max(1) as u32;
    if cursor_x < horiz_offset {
        horiz_offset = cursor_x;
    } else if cursor_x >= horiz_offset + width {
        horiz_offset = cursor_x.saturating_sub(width.saturating_sub(1));
    }

    (line_offset, horiz_offset)
}

fn paint_tabs(
    painter: &mut Painter,
    area: Rect,
    pane: &EditorPaneState,
    theme: &Theme,
    hovered_tab: Option<usize>,
) {
    if area.is_empty() {
        return;
    }

    // Clear tab bar background to avoid leaking old content on partial redraws.
    if pane.tabs.is_empty() {
        painter.fill_rect(area, Style::default().bg(theme.editor_bg));
        return;
    }
    let base = Style::default().bg(theme.tab_bar_bg).fg(theme.palette_fg);
    painter.fill_rect(area, base);

    // 有分层底色时，活动标签与编辑区同色、像从标签栏里“接”下来；没有时用选中色标出。
    let (active_bg, active_fg) = if theme.is_layered() {
        (theme.editor_bg, theme.palette_fg)
    } else {
        (theme.palette_selected_bg, theme.palette_selected_fg)
    };
    let y = area.y;
    let row_clip = Rect::new(area.x, y, area.w, 1.min(area.h));
    let row_layout = compute_tab_row_layout(area, pane, hovered_tab);

    for slot in row_layout.slots {
        let tab = &pane.tabs[slot.index];
        let active = slot.index == pane.active;
        let is_hovered = hovered_tab == Some(slot.index);

        if active && slot.end > slot.start {
            let style = Style::default().bg(active_bg).fg(active_fg);
            painter.fill_rect(Rect::new(slot.start, y, slot.end - slot.start, 1), style);
            painter.vline(
                Pos::new(slot.start, y),
                1,
                ACTIVE_TAB_BAR,
                style.fg(theme.focus_border),
            );
        }

        let text_style = if active {
            Style::default()
                .fg(active_fg)
                .bg(active_bg)
                .add_mod(Mod::BOLD)
        } else {
            Style::default().fg(theme.palette_muted_fg)
        };

        if let Some(dirty_x) = slot.dirty_x {
            let dirty_style = text_style.fg(theme.warning_fg);
            painter.text_clipped(Pos::new(dirty_x, y), "● ", dirty_style, row_clip);
        }

        if slot.title_width > 0 {
            let title = ellipsize_title(tab.title.as_str(), slot.title_width);
            painter.text_clipped(Pos::new(slot.title_x, y), title, text_style, row_clip);
        }

        if is_hovered {
            if let Some(close_x) = slot.close_start {
                if close_x < slot.close_end {
                    let close_style = if active {
                        text_style
                    } else {
                        Style::default().fg(theme.accent_fg)
                    };
                    painter.text_clipped(Pos::new(close_x, y), "×", close_style, row_clip);
                }
            }
        }
    }
}

fn paint_search_bar(painter: &mut Painter, area: Rect, state: &SearchBarState, theme: &Theme) {
    if !state.visible || area.is_empty() || area.h == 0 {
        return;
    }

    let base = Style::default().bg(theme.tab_bar_bg).fg(theme.palette_fg);
    painter.fill_rect(area, base);

    let match_info = search_bar_match_info(state);
    let case_indicator = if state.case_sensitive { "[Aa]" } else { "[aa]" };
    let regex_indicator = if state.use_regex { "[.*]" } else { "[  ]" };

    // Find 行：Search 整条、Replace 顶行共用；Replace 仅多画一行替换框。
    let find_row = Rect::new(area.x, area.y, area.w, 1);
    paint_find_row(
        painter,
        find_row,
        state,
        case_indicator,
        regex_indicator,
        &match_info,
        theme,
    );

    if matches!(state.mode, SearchBarMode::Replace) && area.h >= 2 {
        let replace_area = Rect::new(area.x, area.y.saturating_add(1), area.w, 1);
        let (visible_replace, _replace_start) = windowed_replace_text(
            state.replace_text.as_str(),
            state.cursor_pos,
            state.focused_field == SearchBarField::Replace,
            replace_area.w,
        );
        let label_style = Style::default().fg(theme.header_fg);
        let muted_style = Style::default().fg(theme.palette_muted_fg);
        let replace_style = if state.focused_field == SearchBarField::Replace {
            Style::default().fg(theme.palette_fg)
        } else {
            muted_style
        };

        let mut x = replace_area.x;
        painter.text_clipped(
            Pos::new(x, replace_area.y),
            "Replace: ",
            label_style,
            replace_area,
        );
        x = x.saturating_add("Replace: ".width() as u16);
        painter.text_clipped(
            Pos::new(x, replace_area.y),
            visible_replace,
            replace_style,
            replace_area,
        );
    }
}

/// 绘制搜索栏 Find 行（Search 整条、Replace 顶行共用）。导航按钮位置取自权威的
/// `search_bar_nav_origin`，与 `hit_test_search_bar` 同源，杜绝点击漂移。
fn paint_find_row(
    painter: &mut Painter,
    row: Rect,
    state: &SearchBarState,
    case_indicator: &str,
    regex_indicator: &str,
    match_info: &str,
    theme: &Theme,
) {
    let label_style = Style::default().fg(theme.header_fg);
    let muted_style = Style::default().fg(theme.palette_muted_fg);

    let (visible_text, _start) = windowed_search_text(
        state.search_text.as_str(),
        state.cursor_pos,
        state.focused_field == SearchBarField::Search,
        row.w,
        case_indicator,
        regex_indicator,
        match_info,
    );
    let input_style = if state.focused_field == SearchBarField::Search {
        Style::default().fg(theme.palette_fg)
    } else {
        muted_style
    };

    let mut x = row.x;
    painter.text_clipped(Pos::new(x, row.y), "Find: ", label_style, row);
    x = x.saturating_add("Find: ".width() as u16);

    painter.text_clipped(Pos::new(x, row.y), visible_text, input_style, row);
    x = x.saturating_add(visible_text.width().min(u16::MAX as usize) as u16);

    painter.text_clipped(Pos::new(x, row.y), " ", Style::default(), row);
    x = x.saturating_add(1);

    painter.text_clipped(Pos::new(x, row.y), case_indicator, muted_style, row);
    x = x.saturating_add(case_indicator.width().min(u16::MAX as usize) as u16);

    painter.text_clipped(Pos::new(x, row.y), regex_indicator, muted_style, row);
    x = x.saturating_add(regex_indicator.width().min(u16::MAX as usize) as u16);

    painter.text_clipped(Pos::new(x, row.y), " ", Style::default(), row);
    x = x.saturating_add(1);

    painter.text_clipped(Pos::new(x, row.y), match_info, label_style, row);

    // 导航按钮（▲ ▼ ✕）摆放取权威 nav-origin，命中据此同源定位。
    let (nav_x, _nav_y) = search_bar_nav_origin(row.x, row.y, row.w, state);
    paint_search_bar_nav_buttons(painter, nav_x, row.y, row, theme);
}

/// Paint ▲ ▼ ✕ navigation buttons after match info. Returns the x position after buttons.
fn paint_search_bar_nav_buttons(
    painter: &mut Painter,
    x: u16,
    y: u16,
    row_clip: Rect,
    theme: &Theme,
) -> u16 {
    let style = Style::default().fg(theme.palette_fg);
    painter.text_clipped(Pos::new(x, y), SEARCH_NAV_BUTTONS, style, row_clip);
    x.saturating_add(SEARCH_NAV_BUTTONS_WIDTH)
}

fn windowed_replace_text(
    text: &str,
    cursor_pos: usize,
    focused: bool,
    area_width: u16,
) -> (&str, usize) {
    let prefix = "Replace: ";
    let prefix_w = prefix.width() as u16;
    let available = area_width.saturating_sub(prefix_w) as usize;
    let cursor = if focused { cursor_pos } else { text.len() }.min(text.len());
    let (start, end) = text_window::window(text, cursor, available);
    (&text[start..end], start)
}

fn paint_editor_body(
    painter: &mut Painter,
    layout: &EditorPaneLayout,
    pane: &EditorPaneState,
    config: &EditorConfig,
    theme: &Theme,
    options: EditorPaneRenderOptions,
    markdown: Option<&MarkdownDocument>,
) {
    if layout.editor_area.is_empty() {
        return;
    }

    let base_style = Style::default().bg(theme.editor_bg).fg(theme.palette_fg);
    painter.fill_rect(layout.editor_area, base_style);

    // 没有打开文件时，由工作台在这块区域画启动页。
    let Some(tab) = pane.active_tab() else {
        return;
    };

    let (line_offset, horiz_offset) = effective_viewport(tab, layout, config);
    let scrollbar_metrics = options.show_vertical_scrollbar.then(|| {
        vertical_scrollbar_metrics(
            layout,
            tab.buffer.len_lines().max(1),
            layout.editor_area.h as usize,
            line_offset,
        )
    });
    let height = layout.editor_area.h as usize;
    let visible_lines = tab.visible_lines_in_viewport(line_offset, height.max(1));

    let diagnostics = LineDiagnostics::collect(tab, &visible_lines);

    if config.show_line_numbers && !layout.gutter_area.is_empty() {
        paint_gutter(
            painter,
            layout.gutter_area,
            tab,
            &visible_lines,
            &diagnostics,
            theme,
        );
    }

    if layout.content_area.is_empty() {
        return;
    }

    let syntax = build_syntax_highlights(tab, &visible_lines);

    paint_content(
        painter,
        tab,
        ContentPaintCtx {
            area: layout.content_area,
            visible_lines: &visible_lines,
            diagnostics: &diagnostics,
            horiz_offset,
            highlight_lines: syntax.as_ref(),
            tab_size: config.tab_size,
            theme,
            show_indent_guides: config.show_indent_guides,
            search_matches: &pane.search_bar.matches,
            current_match_index: pane.search_bar.current_match_index,
            markdown,
            transient_row_highlight: options.transient_row_highlight,
        },
    );

    if let Some(metrics) = scrollbar_metrics.flatten() {
        paint_vertical_scrollbar(painter, &metrics, theme);
    }
}

#[derive(Debug, Clone)]
enum SyntaxHighlightLines {
    Shared(Arc<Vec<Arc<Vec<HighlightSpan>>>>),
    // Keep `Owned` as `Arc` per-line spans so stitching multiple segments stays cheap (no deep copy).
    Owned(Vec<Arc<Vec<HighlightSpan>>>),
}

impl SyntaxHighlightLines {
    fn line(&self, index: usize) -> Option<&[HighlightSpan]> {
        match self {
            Self::Shared(lines) => lines.get(index).map(|line| line.as_slice()),
            Self::Owned(lines) => lines.get(index).map(|line| line.as_slice()),
        }
    }
}

fn build_syntax_highlights(
    tab: &EditorTabState,
    visible_lines: &[usize],
) -> Option<SyntaxHighlightLines> {
    if visible_lines.is_empty() {
        return Some(SyntaxHighlightLines::Owned(Vec::new()));
    }

    let first_start = visible_lines[0];
    let mut first_end = first_start.saturating_add(1);
    let mut next = 1usize;
    while next < visible_lines.len() && visible_lines[next] == first_end {
        first_end = first_end.saturating_add(1);
        next = next.saturating_add(1);
    }

    let first = tab.highlight_lines_shared(first_start, first_end)?;
    if next == visible_lines.len() {
        return Some(SyntaxHighlightLines::Shared(first));
    }

    let mut out: Vec<Arc<Vec<HighlightSpan>>> = Vec::with_capacity(visible_lines.len());
    out.extend(first.iter().cloned());

    let mut idx = next;
    while idx < visible_lines.len() {
        let start = visible_lines[idx];
        let mut end = start.saturating_add(1);
        let mut segment_end_idx = idx.saturating_add(1);
        while segment_end_idx < visible_lines.len() && visible_lines[segment_end_idx] == end {
            end = end.saturating_add(1);
            segment_end_idx = segment_end_idx.saturating_add(1);
        }

        let segment = tab.highlight_lines_shared(start, end)?;
        out.extend(segment.iter().cloned());
        idx = segment_end_idx;
    }

    Some(SyntaxHighlightLines::Owned(out))
}

fn paint_gutter(
    painter: &mut Painter,
    area: Rect,
    tab: &EditorTabState,
    lines: &[usize],
    diagnostics: &LineDiagnostics<'_>,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }

    let base_style = Style::default()
        .bg(theme.editor_bg)
        .fg(theme.palette_muted_fg);
    painter.fill_rect(area, base_style);

    let digits_width = area.w.saturating_sub(1) as usize;
    if digits_width == 0 {
        return;
    }

    let highlight_style = Style::default()
        .bg(theme.editor_bg)
        .fg(theme.header_fg)
        .add_mod(Mod::BOLD);
    let active_row = tab.buffer.cursor().0;

    let right = area.right();
    let bottom = area.bottom();
    for y in area.y..bottom {
        let row = (y - area.y) as usize;
        let Some(&line) = lines.get(row) else {
            continue;
        };

        let line_no = line.saturating_add(1);
        let style = if line == active_row {
            highlight_style
        } else {
            base_style
        };

        // Reserve last column for the fold marker.
        if area.w >= 1 {
            let x = right.saturating_sub(1);
            if let Some(marker) = tab.fold_marker_char(line.min(u32::MAX as usize) as u32) {
                painter.text_clipped(
                    Pos::new(x, y),
                    marker.to_string(),
                    style,
                    Rect::new(x, y, 1, 1),
                );
            }
        }

        let style = match diagnostics.shown_at(tab, line) {
            Some((worst, _)) => style.fg(severity_color(theme, worst.severity)),
            None => style,
        };
        let num = line_no.to_string();
        let digits = if num.len() > digits_width {
            &num[num.len().saturating_sub(digits_width)..]
        } else {
            num.as_str()
        };
        if digits.is_empty() {
            continue;
        }

        // Number field is `area.w - 1` wide; the last column is reserved for the fold marker.
        let x_end = right.saturating_sub(1);
        let x_start = x_end.saturating_sub(digits.len().min(u16::MAX as usize) as u16);
        painter.text_clipped(
            Pos::new(x_start, y),
            digits,
            style,
            Rect::new(area.x, y, area.w.saturating_sub(1), 1),
        );
    }
}

#[derive(Clone, Copy, Debug)]
struct TextSegment {
    start: usize,
    end: usize,
    x: u16,
    style: Style,
}

fn flush_text_segment(
    painter: &mut Painter,
    line: &str,
    y: u16,
    clip: Rect,
    seg: &mut Option<TextSegment>,
) {
    let Some(seg) = seg.take() else {
        return;
    };

    let end = seg.end.min(line.len());
    let start = seg.start.min(end);
    if start >= end {
        return;
    }

    painter.text_clipped(Pos::new(seg.x, y), &line[start..end], seg.style, clip);
}

struct ContentPaintCtx<'a> {
    area: Rect,
    visible_lines: &'a [usize],
    diagnostics: &'a LineDiagnostics<'a>,
    horiz_offset: u32,
    highlight_lines: Option<&'a SyntaxHighlightLines>,
    tab_size: u8,
    theme: &'a Theme,
    show_indent_guides: bool,
    search_matches: &'a [Match],
    current_match_index: Option<usize>,
    markdown: Option<&'a MarkdownDocument>,
    transient_row_highlight: Option<TransientRowHighlight>,
}

fn paint_content(painter: &mut Painter, tab: &EditorTabState, ctx: ContentPaintCtx<'_>) {
    let ContentPaintCtx {
        area,
        visible_lines,
        diagnostics,
        horiz_offset,
        highlight_lines,
        tab_size,
        theme,
        show_indent_guides,
        search_matches,
        current_match_index,
        markdown,
        transient_row_highlight,
    } = ctx;
    if area.is_empty() {
        return;
    }

    let base_style = Style::default().bg(theme.editor_bg).fg(theme.palette_fg);
    painter.fill_rect(area, base_style);

    let selection_style = Style::default()
        .bg(theme.palette_selected_bg)
        .fg(theme.palette_selected_fg);

    let snippet_style = Style::default().bg(theme.palette_selected_bg);
    let snippet_span = tab.snippet_active_range();

    // Indent guides should be subtle like VSCode/Helix (no "full bar" feeling).
    let indent_guide_style = Style::default().fg(theme.indent_guide_fg).add_mod(Mod::DIM);

    let tab_size_u8 = tab_size.max(1);
    let tab_size = tab_size_u8 as u32;

    let is_markdown = tab.is_markdown();
    let cursor_row = tab.buffer.cursor().0;
    // 光标贴着的括号与其配对括号——渲染成亮橙加粗，盖掉原本的语法色。
    let bracket_match = tab.matching_bracket();
    let mut match_cursor = visible_lines
        .first()
        .map(|first_line| search_matches.partition_point(|m| m.line < *first_line))
        .unwrap_or(0);

    let bottom = area.bottom();
    for y in area.y..bottom {
        let screen_row = (y - area.y) as usize;
        let Some(&row) = visible_lines.get(screen_row) else {
            continue;
        };

        while match_cursor < search_matches.len() && search_matches[match_cursor].line < row {
            match_cursor += 1;
        }
        let line_match_start = match_cursor;
        while match_cursor < search_matches.len() && search_matches[match_cursor].line == row {
            match_cursor += 1;
        }
        let line_matches = &search_matches[line_match_start..match_cursor];
        // 拖拽落点的临时行高亮（不做常驻当前行高亮）。
        let row_bg = transient_row_bg(theme, transient_row_highlight, row);
        let row_base_style = row_bg.map_or(base_style, |bg| base_style.bg(bg));

        // For markdown non-cursor lines, use WYSIWYG rendering
        if is_markdown && row != cursor_row {
            if let Some(md) = markdown {
                let rendered = md.render_line(row, tab.buffer.rope(), area.w as usize);
                let mut doc_line = doc::from_markdown_rendered(rendered);
                append_markdown_selection_spans(&mut doc_line, tab, row);
                let row_clip = Rect::new(area.x, y, area.w, 1);
                doc::paint_doc_line(
                    painter,
                    Pos::new(area.x, y),
                    area.w,
                    doc::DocPaintLineParams {
                        line: &doc_line,
                        theme,
                        base_style: row_base_style,
                        clip: row_clip,
                        horiz_offset,
                        tab_size: tab_size_u8,
                    },
                );
                continue;
            }
        }

        let selection_ranges =
            cursor_set::selections_for_row(tab.buffer.selection(), &tab.secondary_cursors, row);
        let has_selection = !selection_ranges.is_empty();
        let mut selection_cursor: usize = 0;
        let snippet_range = snippet_range_for_row(snippet_span, row).unwrap_or((0, 0));
        let has_snippet = snippet_range.0 != snippet_range.1;

        // For markdown cursor lines, use markdown source highlighting if no tree-sitter
        let highlight_spans = if is_markdown {
            None // We'll use md_source_spans below
        } else {
            highlight_lines.and_then(|lines| lines.line(screen_row))
        };

        let md_source_spans: Vec<HighlightSpan>;
        let highlight_spans = if is_markdown && highlight_spans.is_none() {
            if let Some(md) = markdown {
                md_source_spans = md.highlight_source_line(row, tab.buffer.rope());
                if md_source_spans.is_empty() {
                    None
                } else {
                    Some(md_source_spans.as_slice())
                }
            } else {
                highlight_spans
            }
        } else {
            highlight_spans
        };

        let underlines = diagnostics.underlines(tab, row);

        let line = tab
            .buffer
            .line_slice(row)
            .map(slice_to_cow)
            .unwrap_or_default();
        let line = line.strip_suffix('\n').unwrap_or(&line);
        let line = line.strip_suffix('\r').unwrap_or(line);

        let mut x = area.x;
        let right = area.right();
        let row_clip = Rect::new(area.x, y, area.w, 1);

        let mut visible = line;
        let mut g_idx_base: usize = 0;
        let mut display_col: u32 = 0;
        let mut byte_offset: usize = 0;
        let has_syntax_spans = highlight_spans.is_some_and(|spans| !spans.is_empty());
        let mut highlight_state = HighlightCacheState::default();
        let mut line_match_cursor: usize = 0;
        let has_line_matches = !line_matches.is_empty();

        if horiz_offset > 0 {
            let start = (horiz_offset as usize).min(line.len());
            let prefix = &line.as_bytes()[..start];
            if line.is_char_boundary(start) && prefix.is_ascii() && memchr(b'\t', prefix).is_none()
            {
                visible = &line[start..];
                g_idx_base = start;
                display_col = start.min(u32::MAX as usize) as u32;
                byte_offset = start;
            }
        }

        let mut seg: Option<TextSegment> = None;

        for (g_rel_idx, g) in visible.graphemes(true).enumerate() {
            let g_idx = g_idx_base + g_rel_idx;
            let g_start = byte_offset;
            byte_offset += g.len();

            let width = if g == "\t" {
                let rem = display_col % tab_size;
                if rem == 0 {
                    tab_size
                } else {
                    tab_size - rem
                }
            } else {
                g.width() as u32
            };

            if width == 0 {
                continue;
            }

            if display_col < horiz_offset {
                display_col += width;
                continue;
            }

            if x >= right {
                flush_text_segment(painter, line, y, row_clip, &mut seg);
                break;
            }

            let mut style = row_base_style;
            let selected = if has_selection {
                while selection_cursor < selection_ranges.len()
                    && g_idx >= selection_ranges[selection_cursor].1
                {
                    selection_cursor += 1;
                }
                selection_cursor < selection_ranges.len()
                    && g_idx >= selection_ranges[selection_cursor].0
                    && g_idx < selection_ranges[selection_cursor].1
            } else {
                false
            };

            if selected {
                style = selection_style;
            } else {
                let syntax_kind = if has_syntax_spans {
                    highlight_kind_cached(highlight_spans, &mut highlight_state, g_start)
                } else {
                    None
                };
                if let Some(kind) = syntax_kind {
                    style = row_base_style
                        .patch(Style::default().fg(theme.syntax_fg(kind.color_group())));
                }
                if has_line_matches {
                    if let Some(bg) = search_match_bg(
                        line_matches,
                        line_match_start,
                        g_start,
                        current_match_index,
                        theme,
                        &mut line_match_cursor,
                    ) {
                        style = style.bg(bg);
                    }
                }

                if has_snippet && g_idx >= snippet_range.0 && g_idx < snippet_range.1 {
                    style = style.patch(snippet_style);
                }

                if let Some(cells) = bracket_match {
                    if cells.iter().any(|&(br, bc)| br == row && bc == g_idx) {
                        style = style.fg(theme.bracket_match_fg).add_mod(Mod::BOLD);
                    }
                }
            }

            let underline = underlines
                .iter()
                .filter(|mark| mark.start <= g_start && g_start < mark.end)
                .map(|mark| mark.severity)
                .min();
            if let Some(severity) = underline {
                style = style
                    .underline(severity_color(theme, severity))
                    .add_mod(Mod::UNDERCURL);
            }

            if g == "\t" {
                flush_text_segment(painter, line, y, row_clip, &mut seg);

                let w = width.min(u16::MAX as u32) as u16;
                let visible_w = w.min(right.saturating_sub(x));
                if visible_w == 0 {
                    break;
                }
                if style != row_base_style {
                    painter.style_rect(Rect::new(x, y, visible_w, 1), style);
                }
                x = x.saturating_add(visible_w);
                display_col += width;
                continue;
            }

            let w = width.min(u16::MAX as u32) as u16;
            if x.saturating_add(w) > right {
                flush_text_segment(painter, line, y, row_clip, &mut seg);
                break;
            }

            if let Some(mut cur) = seg {
                if cur.style == style {
                    cur.end = byte_offset;
                    seg = Some(cur);
                } else {
                    flush_text_segment(painter, line, y, row_clip, &mut seg);
                    seg = Some(TextSegment {
                        start: g_start,
                        end: byte_offset,
                        x,
                        style,
                    });
                }
            } else {
                seg = Some(TextSegment {
                    start: g_start,
                    end: byte_offset,
                    x,
                    style,
                });
            }

            x = x.saturating_add(w);
            display_col += width;
        }

        flush_text_segment(painter, line, y, row_clip, &mut seg);

        // Draw indent guides after the line has been rendered so we can overlay on whitespace.
        if show_indent_guides {
            let indent_len = line.len().saturating_sub(line.trim_start().len());
            if indent_len > 0 {
                let indent_prefix = &line[..indent_len];
                let mut spans_vec: Vec<(u32, u32, usize)> = Vec::new();

                let mut col: u32 = 0;
                for (g_idx, ch) in indent_prefix.chars().enumerate() {
                    let start = col;
                    let w = if ch == '\t' {
                        let rem = col % tab_size;
                        if rem == 0 {
                            tab_size
                        } else {
                            tab_size - rem
                        }
                    } else {
                        1
                    };

                    if w == 0 {
                        continue;
                    }

                    col = col.saturating_add(w);
                    spans_vec.push((start, col, g_idx));
                }

                let indent_width = col;
                let mut level_start_col: u32 = 0;
                let mut guide_span_idx: usize = 0;
                while level_start_col.saturating_add(tab_size) <= indent_width {
                    let guide_col = level_start_col;
                    level_start_col = level_start_col.saturating_add(tab_size);

                    while guide_span_idx + 1 < spans_vec.len()
                        && spans_vec[guide_span_idx].1 <= guide_col
                    {
                        guide_span_idx += 1;
                    }

                    if guide_col < horiz_offset {
                        continue;
                    }
                    let rel = guide_col - horiz_offset;
                    if rel >= area.w as u32 {
                        continue;
                    }
                    let guide_x = area.x.saturating_add(rel as u16);
                    if guide_x >= right {
                        continue;
                    }

                    let guide_g_idx =
                        spans_vec
                            .get(guide_span_idx)
                            .and_then(|(start, end, g_idx)| {
                                (*start <= guide_col && guide_col < *end).then_some(*g_idx)
                            });

                    let selected = has_selection
                        && guide_g_idx.is_some_and(|g_idx| {
                            selection_ranges
                                .iter()
                                .any(|(start, end)| g_idx >= *start && g_idx < *end)
                        });
                    let style = if selected {
                        indent_guide_style.bg(theme.palette_selected_bg)
                    } else {
                        indent_guide_style.bg(row_base_style.bg.unwrap_or(theme.editor_bg))
                    };

                    painter.text_clipped(
                        Pos::new(guide_x, y),
                        INDENT_GUIDE_SYMBOL,
                        style,
                        row_clip,
                    );
                }
            }
        }

        // 行尾只放一样东西：有诊断就让给诊断，免得它被类型提示挤出屏幕。
        let tail = Rect::new(x, y, right.saturating_sub(x), 1);
        if let Some((worst, more)) = diagnostics.shown_at(tab, row) {
            paint_diagnostic_message(painter, tail, worst, more, row_base_style, theme);
        } else if let Some(hints) = tab.inlay_hint_line(row) {
            let style = row_base_style
                .fg(theme.palette_muted_fg)
                .add_mod(Mod::ITALIC);
            painter.text_clipped(Pos::new(tail.x + 1, tail.y), hints.join(" "), style, tail);
        }

        if !tab.secondary_cursors.is_empty() {
            let cursor_style = Style::default()
                .bg(theme.palette_selected_fg)
                .fg(theme.palette_selected_bg);
            for col in cursor_set::secondary_positions_for_row(&tab.secondary_cursors, row) {
                let x_abs = display_x_abs_for_grapheme_col(
                    line,
                    col.min(tab.buffer.line_grapheme_len(row)),
                    tab_size,
                );
                if x_abs < horiz_offset {
                    continue;
                }
                let rel = x_abs - horiz_offset;
                let rel = if rel < area.w as u32 {
                    rel
                } else if rel == area.w as u32 && area.w > 0 {
                    (area.w - 1) as u32
                } else {
                    continue;
                };
                let cursor_x = area.x.saturating_add(rel as u16);
                if cursor_x >= right {
                    continue;
                }
                painter.style_rect(Rect::new(cursor_x, y, 1, 1), cursor_style);
            }
        }
    }
}

fn transient_row_bg(
    theme: &Theme,
    transient_row_highlight: Option<TransientRowHighlight>,
    row: usize,
) -> Option<Color> {
    let highlight = transient_row_highlight?;
    (highlight.row == row).then_some(theme.search_current_match_bg)
}

fn append_markdown_selection_spans(line: &mut DocLine, tab: &EditorTabState, row: usize) {
    let ranges =
        cursor_set::selections_for_row(tab.buffer.selection(), &tab.secondary_cursors, row);
    if ranges.is_empty() {
        return;
    };

    let Some(offset_map) = line.offset_map.as_deref() else {
        return;
    };
    if offset_map.is_empty() || line.text.is_empty() {
        return;
    }

    let rope = tab.buffer.rope();
    let src_line_start_char = rope.line_to_char(row);
    let mut byte_offset = 0usize;
    let mut current_start: Option<usize> = None;
    let mut range_cursor: usize = 0;

    for g in line.text.graphemes(true) {
        let g_start = byte_offset;
        byte_offset = byte_offset.saturating_add(g.len());

        let src_byte = markdown::display_to_source_byte(offset_map, g_start);
        let selected = if src_byte < rope.len_bytes() {
            let src_char = rope.byte_to_char(src_byte);
            let col = src_char.saturating_sub(src_line_start_char);
            while range_cursor < ranges.len() && col >= ranges[range_cursor].1 {
                range_cursor += 1;
            }
            range_cursor < ranges.len()
                && col >= ranges[range_cursor].0
                && col < ranges[range_cursor].1
        } else {
            false
        };

        match (current_start, selected) {
            (None, true) => current_start = Some(g_start),
            (Some(start), false) => {
                line.spans.push(DocSpan {
                    start,
                    end: g_start,
                    kind: DocSpanKind::Selection,
                });
                current_start = None;
            }
            _ => {}
        }
    }

    if let Some(start) = current_start {
        line.spans.push(DocSpan {
            start,
            end: line.text.len(),
            kind: DocSpanKind::Selection,
        });
    }

    if !line.spans.is_empty() {
        line.spans.sort_by_key(|span| (span.start, span.end));
    }
}

fn display_x_abs_for_grapheme_col(line: &str, col: usize, tab_size: u32) -> u32 {
    let mut display_col: u32 = 0;
    let tab_size = tab_size.max(1);
    for (i, g) in line.graphemes(true).enumerate() {
        if i >= col {
            break;
        }
        if g == "\t" {
            let rem = display_col % tab_size;
            display_col += if rem == 0 { tab_size } else { tab_size - rem };
        } else {
            display_col = display_col.saturating_add(g.width() as u32);
        }
    }
    display_col
}

fn paint_vertical_scrollbar(
    painter: &mut Painter,
    metrics: &VerticalScrollbarMetrics,
    theme: &Theme,
) {
    if metrics.track_area.is_empty() || metrics.thumb_area.is_empty() {
        return;
    }

    let track_style = Style::default()
        .bg(theme.editor_bg)
        .fg(theme.palette_muted_fg);
    painter.vline(
        Pos::new(metrics.track_area.x, metrics.track_area.y),
        metrics.track_area.h,
        V_SCROLL_TRACK_SYMBOL,
        track_style,
    );

    let thumb_style = Style::default().bg(theme.editor_bg).fg(theme.header_fg);
    painter.vline(
        Pos::new(metrics.thumb_area.x, metrics.thumb_area.y),
        metrics.thumb_area.h,
        V_SCROLL_THUMB_SYMBOL,
        thumb_style,
    );
}

fn snippet_range_for_row(
    snippet: Option<((usize, usize), (usize, usize))>,
    row: usize,
) -> Option<(usize, usize)> {
    let ((start_row, start_col), (end_row, end_col)) = snippet?;
    if row < start_row || row > end_row {
        return None;
    }

    let (range_start, mut range_end) = if row == start_row && row == end_row {
        (start_col, end_col)
    } else if row == start_row {
        (start_col, usize::MAX)
    } else if row == end_row {
        (0, end_col)
    } else {
        (0, usize::MAX)
    };

    if range_start == range_end {
        range_end = range_end.saturating_add(1);
    }

    Some((range_start, range_end))
}

#[derive(Clone, Copy, Debug, Default)]
struct HighlightCacheState {
    idx: usize,
    active_end: usize,
    active_kind: Option<HighlightKind>,
}

#[inline]
fn highlight_kind_cached(
    highlight_spans: Option<&[HighlightSpan]>,
    state: &mut HighlightCacheState,
    byte_offset: usize,
) -> Option<HighlightKind> {
    let spans = highlight_spans?;

    if state.active_kind.is_some() && byte_offset < state.active_end {
        return state.active_kind;
    }

    while state.idx < spans.len() && spans[state.idx].end <= byte_offset {
        state.idx += 1;
    }

    let span = spans.get(state.idx)?;
    if byte_offset < span.start || byte_offset >= span.end {
        state.active_end = 0;
        state.active_kind = None;
        return None;
    }

    state.active_end = span.end;
    state.active_kind = Some(span.kind);
    Some(span.kind)
}

fn search_match_bg(
    line_matches: &[Match],
    global_start_idx: usize,
    byte_in_line: usize,
    current_match_index: Option<usize>,
    theme: &Theme,
    cursor: &mut usize,
) -> Option<Color> {
    while *cursor < line_matches.len() {
        let offset = *cursor;
        let m = &line_matches[offset];
        let len = m.end.saturating_sub(m.start);
        if len == 0 {
            *cursor += 1;
            continue;
        }

        let start = m.col;
        let end = start.saturating_add(len);
        if byte_in_line >= end {
            *cursor += 1;
            continue;
        }
        if byte_in_line < start {
            return None;
        }

        let idx = global_start_idx.saturating_add(offset);
        return Some(if current_match_index == Some(idx) {
            theme.search_current_match_bg
        } else {
            theme.search_match_bg
        });
    }

    None
}

fn cursor_position_search_bar(area: Rect, state: &SearchBarState) -> Option<(u16, u16)> {
    if area.is_empty() {
        return None;
    }

    let match_info = search_bar_match_info(state);
    let case_indicator = if state.case_sensitive { "[Aa]" } else { "[aa]" };
    let regex_indicator = if state.use_regex { "[.*]" } else { "[  ]" };

    match state.focused_field {
        SearchBarField::Search => {
            let y = area.y;
            let cursor = state.cursor_pos.min(state.search_text.len());
            let (_visible, start) = windowed_search_text(
                state.search_text.as_str(),
                cursor,
                true,
                area.w,
                case_indicator,
                regex_indicator,
                &match_info,
            );
            let before = state.search_text.get(start..cursor).unwrap_or_default();

            let prefix_w = "Find: ".width() as u16;
            let suffix_w = 1u16
                .saturating_add(case_indicator.width() as u16)
                .saturating_add(regex_indicator.width() as u16)
                .saturating_add(1)
                .saturating_add(match_info.width() as u16)
                .saturating_add(SEARCH_NAV_BUTTONS_WIDTH);

            let x = area
                .x
                .saturating_add(prefix_w)
                .saturating_add(before.width() as u16)
                .min(area.x.saturating_add(area.w.saturating_sub(suffix_w)));
            Some((x, y))
        }
        SearchBarField::Replace => {
            let y = area.y.saturating_add(1);
            if y >= area.bottom() {
                return None;
            }

            let cursor = state.cursor_pos.min(state.replace_text.len());
            let (_visible, start) =
                windowed_replace_text(state.replace_text.as_str(), cursor, true, area.w);
            let before = state.replace_text.get(start..cursor).unwrap_or_default();

            let prefix_w = "Replace: ".width() as u16;
            let x = area
                .x
                .saturating_add(prefix_w)
                .saturating_add(before.width() as u16)
                .min(area.x.saturating_add(area.w.saturating_sub(1)));
            Some((x, y))
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/render.rs"]
mod tests;
