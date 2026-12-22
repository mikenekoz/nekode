use crate::core::grapheme::graphemes;
use crate::core::text_window::{self, cells, column_of};
use crate::kernel::editor::{
    cursor_column, EditorPaneState, EditorTabState, EditorViewportState, HighlightSpan,
    OutlineItem, PreviewSpan, ScreenRow, SearchBarField, SearchBarMode, SearchBarState,
};
use crate::kernel::language::IndentUnit;
use crate::kernel::notes::NoteMark;
use crate::kernel::services::ports::EditorConfig;
use crate::models::cursor::selected_columns;
use crate::models::Match;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::doc::{paint_doc_line, paint_line, DocSpanKind};
use crate::views::markdown::MarkdownDocument;
use crate::views::notes::paint_note_mark;
use crate::views::severity_color;
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

use super::changes::{change_color, paint_change_mark, paint_old_rows};
use super::coord::shows_source;
use super::diagnostics::{paint_diagnostic_message, LineDiagnostics};
use super::layout::{vertical_scrollbar_metrics, EditorPaneLayout, VerticalScrollbarMetrics};
use super::preview::{Origin, PreviewLine};
use super::search_bar_layout::{
    search_bar_match_info, search_bar_nav_origin, windowed_search_text, SEARCH_NAV_BUTTONS_WIDTH,
};
use super::sticky::ScreenLines;

// U+250A "BOX DRAWINGS LIGHT QUADRUPLE DASH VERTICAL" keeps guides subtle.
const INDENT_GUIDE_SYMBOL: &str = "\u{250A}";

/// Width of the search bar navigation buttons: " ▲ ▼ ✕"
const SEARCH_NAV_BUTTONS: &str = " \u{25B2} \u{25BC} \u{2715}";
const V_SCROLL_TRACK_SYMBOL: char = '│';
const V_SCROLL_THUMB_SYMBOL: char = '█';

#[derive(Debug, Clone, Copy, Default)]
pub struct TransientRowHighlight {
    pub row: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EditorPaneRenderOptions<'a> {
    pub show_vertical_scrollbar: bool,
    pub transient_row_highlight: Option<TransientRowHighlight>,
    /// 用来把滚过去的函数头固定在顶部；空的就不固定。
    pub outline: &'a [OutlineItem],
}

/// 正文、滚动条和搜索栏。标签栏由 `TabRow::paint` 画。
pub fn paint_editor_pane(
    painter: &mut Painter,
    layout: &EditorPaneLayout,
    pane: &EditorPaneState,
    config: &EditorConfig,
    theme: &Theme,
    options: EditorPaneRenderOptions<'_>,
    markdown: Option<&MarkdownDocument>,
) {
    if layout.area.is_empty() {
        return;
    }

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
    let view = effective_viewport(tab, layout, config);

    if layout.content_area.is_empty() {
        return None;
    }

    let cursor = ScreenRow::text(tab.buffer.cursor().0);
    let screen_row = tab
        .screen_rows(&view)
        .iter()
        .position(|row| *row == cursor)?;

    let cursor_x_abs = cursor_column(&tab.buffer, config.tab_size);
    let cursor_x_rel = cursor_x_abs.saturating_sub(view.horiz_offset);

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

/// 按这次的布局跟着光标滚动之后，显示哪一部分。
pub fn effective_viewport(
    tab: &EditorTabState,
    layout: &EditorPaneLayout,
    config: &EditorConfig,
) -> EditorViewportState {
    let mut viewport = tab.viewport;
    if layout.editor_area.h > 0 && layout.content_area.w > 0 {
        viewport.height = layout.editor_area.h as usize;
        viewport.width = layout.content_area.w as usize;
        tab.scroll_into_view(&mut viewport, config.tab_size);
    }
    viewport
}

fn paint_search_bar(painter: &mut Painter, area: Rect, state: &SearchBarState, theme: &Theme) {
    if !state.visible || area.is_empty() || area.h == 0 {
        return;
    }

    let base = Style::default().bg(theme.tab_bar_bg).fg(theme.palette_fg);
    painter.fill_rect(area, base);

    let match_info = search_bar_match_info(state);
    let case_indicator = if state.query.case_sensitive {
        "[Aa]"
    } else {
        "[aa]"
    };
    let regex_indicator = if state.query.is_regex { "[.*]" } else { "[  ]" };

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
        state.query.pattern.as_str(),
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
    options: EditorPaneRenderOptions<'_>,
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

    let view = effective_viewport(tab, layout, config);
    let horiz_offset = view.horiz_offset;
    let scrollbar_metrics = options.show_vertical_scrollbar.then(|| {
        vertical_scrollbar_metrics(
            layout,
            tab.buffer.len_lines().max(1),
            layout.editor_area.h as usize,
            view.line_offset,
        )
    });
    let ScreenLines { rows, sticky } = ScreenLines::new(tab, options.outline, &view);

    let diagnostics = LineDiagnostics::collect(tab, &rows);

    if config.show_line_numbers && !layout.gutter_area.is_empty() {
        let relative = config.relative_line_numbers;
        paint_gutter(
            painter,
            layout.gutter_area,
            tab,
            &rows,
            &diagnostics,
            relative,
            theme,
        );
    }

    if layout.content_area.is_empty() {
        return;
    }

    let columns = horiz_offset..horiz_offset + u32::from(layout.content_area.w);
    let highlight_lines = highlight_rows(tab, &rows, columns, config.tab_size);

    paint_content(
        painter,
        tab,
        ContentPaintCtx {
            area: layout.content_area,
            rows: &rows,
            diagnostics: &diagnostics,
            horiz_offset,
            highlight_lines: highlight_lines.unwrap_or_default(),
            tab_size: config.tab_size,
            theme,
            indent_guides: config.show_indent_guides.then(|| match tab.indent_unit() {
                IndentUnit::Tabs(_) => config.tab_size.max(1),
                IndentUnit::Spaces(width) => width,
            }),
            search_matches: &pane.search_bar.matches,
            current_match_index: pane.search_bar.current_match_index,
            markdown: markdown.filter(|_| tab.is_markdown()),
            transient_row_highlight: options.transient_row_highlight,
            brackets: tab.matching_bracket(),
            tabstop: tab.active_tabstop(),
        },
    );

    let columns = (horiz_offset, config.tab_size);
    paint_old_rows(painter, layout, tab, &rows, columns, theme);

    // 固定住的函数头换个底色，和下面滚动的正文分开。
    let header = Rect::new(
        layout.editor_area.x,
        layout.editor_area.y,
        layout.content_area.right() - layout.editor_area.x,
        sticky as u16,
    );
    painter.style_rect(header, Style::default().bg(theme.sticky_header_bg()));

    if let Some(metrics) = scrollbar_metrics.flatten() {
        paint_vertical_scrollbar(painter, &metrics, theme);
    }
}

/// 屏幕上每一行的高亮，很长的行只算露出来的那几列。行号连着的一起算。
fn highlight_rows(
    tab: &EditorTabState,
    rows: &[ScreenRow],
    columns: Range<u32>,
    tab_size: u8,
) -> Option<Vec<Vec<HighlightSpan>>> {
    let part = |row| {
        let line = tab.buffer.line(row);
        let byte_at = |column| {
            let cell = cells(&line, column, tab_size).next();
            cell.map_or(line.len(), |cell| cell.byte)
        };
        byte_at(columns.start)..byte_at(columns.end)
    };
    let mut highlights = Vec::with_capacity(rows.len());
    let follows = |row: &ScreenRow, next: &ScreenRow| {
        row.is_text() && next.is_text() && row.line + 1 == next.line
    };
    for run in rows.chunk_by(follows) {
        let first = run[0];
        if first.is_text() {
            highlights.extend(tab.highlight_lines(first.line..first.line + run.len(), part)?);
        } else {
            highlights.push(Vec::new());
        }
    }
    Some(highlights)
}

fn paint_gutter(
    painter: &mut Painter,
    area: Rect,
    tab: &EditorTabState,
    rows: &[ScreenRow],
    diagnostics: &LineDiagnostics<'_>,
    relative: bool,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }

    let base_style = Style::default()
        .bg(theme.editor_bg)
        .fg(theme.palette_muted_fg);
    painter.fill_rect(area, base_style);

    // 行号后面依次是批注标记和折叠标记。
    let marks_width = 1 + u16::from(!tab.note_marks.is_empty());
    let digits_width = area.w.saturating_sub(marks_width) as usize;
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
        let row = rows.get((y - area.y) as usize);
        let Some(&ScreenRow { line, part: 0 }) = row else {
            continue;
        };

        // 光标那一行仍然写它是第几行。
        let line_no = match relative && line != active_row {
            true => distance(tab, active_row, line),
            false => line.saturating_add(1),
        };
        let style = if line == active_row {
            highlight_style
        } else {
            base_style
        };

        // Reserve last column for the fold marker.
        if area.w >= 1 {
            let x = right.saturating_sub(1);
            let change = tab.line_change(line);
            if let Some(marker) = tab.fold_marker_char(line.min(u32::MAX as usize) as u32) {
                let style = match change {
                    Some(change) => style.fg(change_color(theme, change)),
                    None => style,
                };
                painter.text_clipped(
                    Pos::new(x, y),
                    marker.to_string(),
                    style,
                    Rect::new(x, y, 1, 1),
                );
            } else if let Some(change) = change {
                paint_change_mark(painter, Rect::new(x, y, 1, 1), change, theme);
            }
        }

        if let Some(mark) = NoteMark::at(tab.note_marks.iter().cloned(), line) {
            paint_note_mark(
                painter,
                Pos::new(right - marks_width, y),
                &mark,
                line,
                theme,
            );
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

        let x_end = right.saturating_sub(marks_width);
        let x_start = x_end.saturating_sub(digits.len().min(u16::MAX as usize) as u16);
        painter.text_clipped(
            Pos::new(x_start, y),
            digits,
            style,
            Rect::new(area.x, y, area.w.saturating_sub(marks_width), 1),
        );
    }
}

/// 从一行到另一行按几下 `j`；折叠起来的不算。
fn distance(tab: &EditorTabState, from: usize, to: usize) -> usize {
    let (top, bottom) = (from.min(to), from.max(to));
    (top..bottom)
        .filter(|row| !tab.is_folded_away(row + 1))
        .count()
}

struct ContentPaintCtx<'a> {
    area: Rect,
    rows: &'a [ScreenRow],
    diagnostics: &'a LineDiagnostics<'a>,
    horiz_offset: u32,
    /// 和 `rows` 一一对应；没有语法时是空的。
    highlight_lines: Vec<Vec<HighlightSpan>>,
    tab_size: u8,
    theme: &'a Theme,
    /// 隔几列画一条缩进引导线；不画时没有。
    indent_guides: Option<u8>,
    search_matches: &'a [Match],
    current_match_index: Option<usize>,
    markdown: Option<&'a MarkdownDocument>,
    transient_row_highlight: Option<TransientRowHighlight>,
    /// 光标贴着的括号和与它配对的那个。
    brackets: Option<[(usize, usize); 2]>,
    /// 正在填写的片段占位符。
    tabstop: Option<Range<(usize, usize)>>,
}

/// 屏幕上的一行，以及叠在文字上的各种标记。
struct ContentRow<'a> {
    row: usize,
    area: Rect,
    line: &'a str,
    base: Style,
    /// 选中的列。
    selected: Vec<(usize, usize)>,
    /// 查找到的内容在行内的字节范围，以及是不是当前这一处。
    matches: Vec<(Range<usize>, bool)>,
    /// 摊开的改动里加上的字节。
    added: Vec<Range<usize>>,
}

impl ContentRow<'_> {
    fn is_selected(&self, index: usize) -> bool {
        let mut selected = self.selected.iter();
        selected.any(|(start, end)| (*start..*end).contains(&index))
    }
}

fn paint_content(painter: &mut Painter, tab: &EditorTabState, ctx: ContentPaintCtx<'_>) {
    let theme = ctx.theme;
    let base = Style::default().bg(theme.editor_bg).fg(theme.palette_fg);
    painter.fill_rect(ctx.area, base);

    let rows = (ctx.area.y..ctx.area.bottom()).zip(ctx.rows);
    for (screen_row, (y, &screen)) in rows.enumerate() {
        let ScreenRow { line: row, part: 0 } = screen else {
            continue;
        };
        let line = tab.buffer.line(row);
        let first_match = ctx.search_matches.partition_point(|m| m.line < row);
        let matches = ctx.search_matches[first_match..].iter().enumerate();
        let matches = matches.take_while(|(_, found)| found.line == row);
        // 刚跳转到的那一行亮一下（不做常驻的当前行高亮）。
        let is_target = ctx.transient_row_highlight.is_some_and(|h| h.row == row);
        let added = tab.added_words(row);
        let content = ContentRow {
            row,
            area: Rect::new(ctx.area.x, y, ctx.area.w, 1),
            line: &line,
            base: match (is_target, &added) {
                (true, _) => base.bg(theme.search_current_match_bg),
                (_, Some(_)) => base.bg(theme.added_bg),
                _ => base,
            },
            selected: selected_columns(tab.selections(), row),
            matches: matches
                .map(|(index, found)| {
                    let bytes = found.col..found.col + (found.end - found.start);
                    (bytes, ctx.current_match_index == Some(first_match + index))
                })
                .collect(),
            added: added.unwrap_or_default(),
        };
        if content.base != base {
            painter.fill_rect(content.area, content.base);
        }

        let spans = tab.previewed_in(row);
        if !spans.is_empty() {
            let highlights = ctx.highlight_lines.get(screen_row);
            let highlights = highlights.map_or(&[][..], Vec::as_slice);
            paint_preview_row(painter, &ctx, highlights, &content, &spans);
            continue;
        }

        // Markdown 按排版后的样子显示，光标所在的行显示原文。
        let rendered = ctx.markdown.filter(|md| !shows_source(tab, md, row));
        if let Some(markdown) = rendered {
            paint_markdown_row(painter, tab, &ctx, markdown, &content);
            continue;
        }
        let end = match ctx.markdown {
            Some(markdown) => {
                let highlights = markdown.source_highlights(row, tab.buffer.rope());
                paint_source_row(painter, tab, &ctx, &highlights, &content)
            }
            None => {
                let highlights = ctx.highlight_lines.get(screen_row);
                let highlights = highlights.map_or(&[][..], Vec::as_slice);
                paint_source_row(painter, tab, &ctx, highlights, &content)
            }
        };
        if let Some(level) = ctx.indent_guides {
            paint_indent_guides(painter, &ctx, &content, level);
        }

        // 行尾只放一样东西：有诊断就让给诊断，免得它被类型提示挤出屏幕。
        let tail = Rect::new(end, y, ctx.area.right() - end, 1);
        if let Some((worst, more)) = ctx.diagnostics.shown_at(tab, row) {
            paint_diagnostic_message(painter, tail, worst, more, content.base, theme);
        } else if let Some(hints) = tab.inlay_hint_line(row) {
            let style = content.base.fg(theme.palette_muted_fg);
            let style = style.add_mod(Mod::ITALIC);
            let at = Pos::new(tail.x + 2, tail.y);
            painter.text_clipped(at, hints.join(" · "), style, tail);
        }
        paint_secondary_cursors(painter, tab, &ctx, &content);
    }
}

/// 画一行替换之后的样子。
fn paint_preview_row(
    painter: &mut Painter,
    ctx: &ContentPaintCtx<'_>,
    highlights: &[HighlightSpan],
    content: &ContentRow<'_>,
    spans: &[PreviewSpan<'_>],
) {
    let theme = ctx.theme;
    let shown = PreviewLine::new(content.line, spans);
    let (skip, tab_size) = (ctx.horiz_offset, ctx.tab_size);
    paint_line(painter, content.area, &shown.text, skip, tab_size, |cell| {
        let (origin, byte) = shown.origin_of(cell.byte);
        if origin == Origin::New {
            return content.base.bg(theme.added_word_bg);
        }
        let mut spans = highlights.iter();
        let span = spans.find(|span| (span.start..span.end).contains(&byte));
        let style = match span {
            Some(span) => content.base.fg(theme.syntax_fg(span.kind.color_group())),
            None => content.base,
        };
        match origin {
            Origin::Found => style.bg(theme.search_match_bg),
            Origin::Gone => style.bg(theme.deleted_word_bg),
            _ => style,
        }
    });
}

/// 画一行原文，返回文字后面那一格的横坐标。
fn paint_source_row(
    painter: &mut Painter,
    tab: &EditorTabState,
    ctx: &ContentPaintCtx<'_>,
    highlights: &[HighlightSpan],
    content: &ContentRow<'_>,
) -> u16 {
    let &ContentRow {
        row,
        area,
        line,
        base,
        ..
    } = content;
    let theme = ctx.theme;
    let is_bracket = |pos| ctx.brackets.is_some_and(|brackets| brackets.contains(&pos));
    // 空的占位符也标出一格。
    let in_tabstop = |pos| {
        let tabstop = ctx.tabstop.as_ref();
        tabstop.is_some_and(|stop| stop.start == pos || stop.contains(&pos))
    };
    let underlines = ctx.diagnostics.underlines(tab, row);
    let mut highlights = highlights.iter().peekable();
    let mut matches = content.matches.iter().peekable();
    paint_line(
        painter,
        area,
        line,
        ctx.horiz_offset,
        ctx.tab_size,
        |cell| {
            while highlights.next_if(|span| span.end <= cell.byte).is_some() {}
            while matches.next_if(|(m, _)| m.end <= cell.byte).is_some() {}
            let mut style = base;
            if content.is_selected(cell.index) {
                style = Style::default()
                    .bg(theme.palette_selected_bg)
                    .fg(theme.palette_selected_fg);
            } else {
                if let Some(span) = highlights.peek().filter(|span| span.start <= cell.byte) {
                    style = style.fg(theme.syntax_fg(span.kind.color_group()));
                }
                if content.added.iter().any(|added| added.contains(&cell.byte)) {
                    style = style.bg(theme.added_word_bg);
                }
                if let Some((_, is_current)) = matches.peek().filter(|(m, _)| m.start <= cell.byte)
                {
                    style = style.bg(match is_current {
                        true => theme.search_current_match_bg,
                        false => theme.search_match_bg,
                    });
                }
                if in_tabstop((row, cell.index)) {
                    style = style.bg(theme.palette_selected_bg);
                }
                if is_bracket((row, cell.index)) {
                    style = style.fg(theme.bracket_match_fg).add_mod(Mod::BOLD);
                }
            }
            let marks = underlines.iter();
            let marks = marks.filter(|mark| (mark.start..mark.end).contains(&cell.byte));
            match marks.map(|mark| mark.severity).min() {
                Some(severity) => style
                    .underline(severity_color(theme, severity))
                    .add_mod(Mod::UNDERCURL),
                None => style,
            }
        },
    )
}

/// 缩进引导线要淡，像 VS Code 和 Helix 那样，不能抢眼。
fn paint_indent_guides(
    painter: &mut Painter,
    ctx: &ContentPaintCtx<'_>,
    content: &ContentRow<'_>,
    level: u8,
) {
    let ContentRow { line, area, .. } = content;
    let theme = ctx.theme;
    let level = u32::from(level);
    let indent = &line[..line.len() - line.trim_start().len()];
    let width = column_of(indent, usize::MAX, ctx.tab_size);
    for cell in cells(indent, ctx.horiz_offset, ctx.tab_size) {
        let is_level = cell.column % level == 0 && cell.column + level <= width;
        let Some(x) = cell.column.checked_sub(ctx.horiz_offset) else {
            continue;
        };
        if x >= u32::from(area.w) {
            break;
        }
        if is_level {
            let bg = match content.is_selected(cell.index) {
                true => theme.palette_selected_bg,
                false => content.base.bg.unwrap_or(theme.editor_bg),
            };
            let style = Style::default().fg(theme.indent_guide_fg).bg(bg);
            let pos = Pos::new(area.x + x as u16, area.y);
            painter.text_clipped(pos, INDENT_GUIDE_SYMBOL, style.add_mod(Mod::DIM), *area);
        }
    }
}

/// 终端只有一个光标，其余的自己画。
fn paint_secondary_cursors(
    painter: &mut Painter,
    tab: &EditorTabState,
    ctx: &ContentPaintCtx<'_>,
    content: &ContentRow<'_>,
) {
    let area = content.area;
    // 反显在哪种配色下都看得见。
    let style = Style::default().add_mod(Mod::REVERSE);
    let cursors = tab.secondary_cursors.iter().map(|cursor| cursor.pos);
    for (_, col) in cursors.filter(|pos| pos.0 == content.row) {
        let column = column_of(content.line, col, ctx.tab_size);
        // 正好在右边界外时画在最后一格上。
        let x = column.checked_sub(ctx.horiz_offset);
        if let Some(x) = x.filter(|x| *x <= u32::from(area.w)) {
            let x = area.x + (x as u16).min(area.w - 1);
            painter.style_rect(Rect::new(x, area.y, 1, 1), style);
        }
    }
}

fn paint_markdown_row(
    painter: &mut Painter,
    tab: &EditorTabState,
    ctx: &ContentPaintCtx<'_>,
    markdown: &MarkdownDocument,
    content: &ContentRow<'_>,
) {
    let area = content.area;
    let mut line = markdown.render_line(content.row, tab.buffer.rope(), area.w.into());
    for (bytes, is_current) in &content.matches {
        line.mark_source(bytes.clone(), DocSpanKind::Match(*is_current));
    }
    let byte_of = |col: usize| {
        let before = graphemes(content.line).take(col);
        before.map(str::len).sum::<usize>()
    };
    for (start, end) in &content.selected {
        line.mark_source(byte_of(*start)..byte_of(*end), DocSpanKind::Selection);
    }
    let (skip, tab_size) = (ctx.horiz_offset, ctx.tab_size);
    paint_doc_line(
        painter,
        area,
        &line,
        skip,
        tab_size,
        ctx.theme,
        content.base,
    );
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

fn cursor_position_search_bar(area: Rect, state: &SearchBarState) -> Option<(u16, u16)> {
    if area.is_empty() {
        return None;
    }

    let match_info = search_bar_match_info(state);
    let case_indicator = if state.query.case_sensitive {
        "[Aa]"
    } else {
        "[aa]"
    };
    let regex_indicator = if state.query.is_regex { "[.*]" } else { "[  ]" };

    match state.focused_field {
        SearchBarField::Search => {
            let y = area.y;
            let cursor = state.cursor_pos.min(state.query.pattern.len());
            let (_visible, start) = windowed_search_text(
                state.query.pattern.as_str(),
                cursor,
                true,
                area.w,
                case_indicator,
                regex_indicator,
                &match_info,
            );
            let before = state.query.pattern.get(start..cursor).unwrap_or_default();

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
