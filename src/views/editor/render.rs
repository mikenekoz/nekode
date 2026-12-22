use crate::core::grapheme::graphemes;
use crate::core::text_window::{self, cells, column_of, Cell};
use crate::kernel::editor::{
    clamp_and_follow, cursor_column, EditorPaneState, EditorTabState, HighlightSpan,
    SearchBarField, SearchBarMode, SearchBarState,
};
use crate::kernel::services::ports::EditorConfig;
use crate::models::cursor::selected_columns;
use crate::models::Match;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::ui::core::theme::Theme;
use crate::views::doc::{self, DocSpan, DocSpanKind};
use crate::views::markdown::{self, MarkdownDocument};
use crate::views::severity_color;
use std::ops::Range;
use unicode_width::UnicodeWidthStr;

use super::diagnostics::{paint_diagnostic_message, LineDiagnostics};
use super::layout::{vertical_scrollbar_metrics, EditorPaneLayout, VerticalScrollbarMetrics};
use super::search_bar_layout::{
    search_bar_match_info, search_bar_nav_origin, windowed_search_text, SEARCH_NAV_BUTTONS_WIDTH,
};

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
pub struct EditorPaneRenderOptions {
    pub show_vertical_scrollbar: bool,
    pub transient_row_highlight: Option<TransientRowHighlight>,
}

/// 正文、滚动条和搜索栏。标签栏由 `TabRow::paint` 画。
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

    let cursor_x_abs = cursor_column(&tab.buffer, config.tab_size);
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

/// 按这次的布局跟着光标滚动之后，从哪一行、哪一列开始显示。
fn effective_viewport(
    tab: &EditorTabState,
    layout: &EditorPaneLayout,
    config: &EditorConfig,
) -> (usize, u32) {
    let mut viewport = tab.viewport;
    if layout.editor_area.h > 0 && layout.content_area.w > 0 {
        viewport.height = layout.editor_area.h as usize;
        viewport.width = layout.content_area.w as usize;
        clamp_and_follow(&mut viewport, &tab.buffer, config.tab_size);
    }
    (viewport.line_offset, viewport.horiz_offset)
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

    let columns = horiz_offset..horiz_offset + u32::from(layout.content_area.w);
    let highlight_lines = highlight_visible_lines(tab, &visible_lines, columns, config.tab_size);

    paint_content(
        painter,
        tab,
        ContentPaintCtx {
            area: layout.content_area,
            visible_lines: &visible_lines,
            diagnostics: &diagnostics,
            horiz_offset,
            highlight_lines: highlight_lines.unwrap_or_default(),
            tab_size: config.tab_size,
            theme,
            show_indent_guides: config.show_indent_guides,
            search_matches: &pane.search_bar.matches,
            current_match_index: pane.search_bar.current_match_index,
            markdown: markdown.filter(|_| tab.is_markdown()),
            transient_row_highlight: options.transient_row_highlight,
            brackets: tab.matching_bracket(),
            tabstop: tab.active_tabstop(),
        },
    );

    if let Some(metrics) = scrollbar_metrics.flatten() {
        paint_vertical_scrollbar(painter, &metrics, theme);
    }
}

/// 每个可见行的高亮，很长的行只算露出来的那几列。折叠会让可见行不连续，连着的一起算。
fn highlight_visible_lines(
    tab: &EditorTabState,
    visible_lines: &[usize],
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
    let mut highlights = Vec::with_capacity(visible_lines.len());
    for run in visible_lines.chunk_by(|line, next| line + 1 == *next) {
        highlights.extend(tab.highlight_lines(run[0]..run[0] + run.len(), part)?);
    }
    Some(highlights)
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

struct ContentPaintCtx<'a> {
    area: Rect,
    visible_lines: &'a [usize],
    diagnostics: &'a LineDiagnostics<'a>,
    horiz_offset: u32,
    /// 和 `visible_lines` 一一对应；没有语法时是空的。
    highlight_lines: Vec<Vec<HighlightSpan>>,
    tab_size: u8,
    theme: &'a Theme,
    show_indent_guides: bool,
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

    let rows = (ctx.area.y..ctx.area.bottom()).zip(ctx.visible_lines);
    for (screen_row, (y, &row)) in rows.enumerate() {
        let line = tab.buffer.line(row);
        let first_match = ctx.search_matches.partition_point(|m| m.line < row);
        let matches = ctx.search_matches[first_match..].iter().enumerate();
        let matches = matches.take_while(|(_, found)| found.line == row);
        // 拖拽落点的临时行高亮（不做常驻当前行高亮）。
        let is_target = ctx.transient_row_highlight.is_some_and(|h| h.row == row);
        let content = ContentRow {
            row,
            area: Rect::new(ctx.area.x, y, ctx.area.w, 1),
            line: &line,
            base: match is_target {
                true => base.bg(theme.search_current_match_bg),
                false => base,
            },
            selected: selected_columns(tab.selections(), row),
            matches: matches
                .map(|(index, found)| {
                    let bytes = found.col..found.col + (found.end - found.start);
                    (bytes, ctx.current_match_index == Some(first_match + index))
                })
                .collect(),
        };

        // Markdown 按排版后的样子显示，光标所在的行显示原文。
        let is_cursor_row = row == tab.buffer.cursor().0;
        if let Some(markdown) = ctx.markdown.filter(|_| !is_cursor_row) {
            paint_markdown_row(painter, tab, &ctx, markdown, &content);
            continue;
        }
        let end = match ctx.markdown {
            Some(markdown) => {
                let highlights = markdown.highlight_source_line(row, tab.buffer.rope());
                paint_source_row(painter, tab, &ctx, &highlights, &content)
            }
            None => {
                let highlights = ctx.highlight_lines.get(screen_row);
                let highlights = highlights.map_or(&[][..], Vec::as_slice);
                paint_source_row(painter, tab, &ctx, highlights, &content)
            }
        };
        if ctx.show_indent_guides {
            paint_indent_guides(painter, &ctx, &content);
        }

        // 行尾只放一样东西：有诊断就让给诊断，免得它被类型提示挤出屏幕。
        let tail = Rect::new(end, y, ctx.area.right() - end, 1);
        if let Some((worst, more)) = ctx.diagnostics.shown_at(tab, row) {
            paint_diagnostic_message(painter, tail, worst, more, content.base, theme);
        } else if let Some(hints) = tab.inlay_hint_line(row) {
            let style = content.base.fg(theme.palette_muted_fg);
            let style = style.add_mod(Mod::ITALIC);
            painter.text_clipped(Pos::new(tail.x + 1, tail.y), hints.join(" "), style, tail);
        }
        paint_secondary_cursors(painter, tab, &ctx, &content);
    }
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
    let mut style_of = |cell: &Cell<'_>| {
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
            if let Some((_, is_current)) = matches.peek().filter(|(m, _)| m.start <= cell.byte) {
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
    };

    // 样式相同的连在一起画。
    let mut run: Option<(u16, Range<usize>, Style)> = None;
    let flush = |run: Option<(u16, Range<usize>, Style)>, painter: &mut Painter| {
        if let Some((x, bytes, style)) = run {
            painter.text_clipped(Pos::new(x, area.y), &line[bytes], style, area);
        }
    };
    let mut end = area.x;
    for cell in cells(line, ctx.horiz_offset, ctx.tab_size).filter(|cell| cell.width > 0) {
        let left = cell.column.saturating_sub(ctx.horiz_offset);
        if left >= u32::from(area.w) {
            break;
        }
        let x = area.x + left as u16;
        end = area.x + (cell.end() - ctx.horiz_offset).min(u32::from(area.w)) as u16;
        let style = style_of(&cell);
        // Tab 和只露出一部分的宽字符没有字可画，只铺底色。
        if cell.text == "\t" || u32::from(end - x) < cell.width {
            flush(run.take(), painter);
            if style != base {
                painter.style_rect(Rect::new(x, area.y, end - x, 1), style);
            }
            continue;
        }
        let bytes = cell.byte..cell.byte + cell.text.len();
        match &mut run {
            Some((_, run, same)) if *same == style && run.end == bytes.start => run.end = bytes.end,
            _ => flush(run.replace((x, bytes, style)), painter),
        }
    }
    flush(run, painter);
    end
}

/// 缩进引导线要淡，像 VS Code 和 Helix 那样，不能抢眼。
fn paint_indent_guides(painter: &mut Painter, ctx: &ContentPaintCtx<'_>, content: &ContentRow<'_>) {
    let ContentRow { line, area, .. } = content;
    let theme = ctx.theme;
    let tab_size = u32::from(ctx.tab_size.max(1));
    let indent = &line[..line.len() - line.trim_start().len()];
    let width = column_of(indent, usize::MAX, ctx.tab_size);
    for cell in cells(indent, ctx.horiz_offset, ctx.tab_size) {
        let is_level = cell.column % tab_size == 0 && cell.column + tab_size <= width;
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
    let style = Style::default()
        .bg(ctx.theme.palette_selected_fg)
        .fg(ctx.theme.palette_selected_bg);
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
    let rendered = markdown.render_line(content.row, tab.buffer.rope(), area.w as usize);
    let mut line = doc::from_markdown_rendered(rendered);

    // 选区和查找结果记的是原文的位置，换算到排版之后的文字上。
    let byte_of = |col: usize| {
        let before = graphemes(content.line).take(col);
        before.map(str::len).sum::<usize>()
    };
    let selected = content.selected.iter();
    let selected = selected.map(|(start, end)| {
        let bytes = byte_of(*start)..byte_of(*end);
        (bytes, DocSpanKind::Selection)
    });
    let matches = content.matches.iter();
    let matches = matches.map(|(bytes, current)| (bytes.clone(), DocSpanKind::Match(*current)));
    let offset_map = line.offset_map.as_deref().unwrap_or_default();
    let mut marks: Vec<DocSpan> = Vec::new();
    for (bytes, kind) in selected.chain(matches) {
        for cell in cells(&line.text, 0, 1) {
            if !bytes.contains(&markdown::display_to_source_byte(offset_map, cell.byte)) {
                continue;
            }
            let end = cell.byte + cell.text.len();
            match marks.last_mut() {
                Some(last) if last.kind == kind && last.end == cell.byte => last.end = end,
                _ => marks.push(DocSpan {
                    start: cell.byte,
                    end,
                    kind,
                }),
            }
        }
    }
    line.spans.extend(marks);
    line.spans.sort_by_key(|span| (span.start, span.end));

    let params = doc::DocPaintLineParams {
        line: &line,
        theme: ctx.theme,
        base_style: content.base,
        clip: area,
        horiz_offset: ctx.horiz_offset,
        tab_size: ctx.tab_size,
    };
    doc::paint_doc_line(painter, Pos::new(area.x, area.y), area.w, params);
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
