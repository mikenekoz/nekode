use super::super::Workbench;
use crate::core::text_window::keep_tail;
use crate::kernel::{OverlayKind, ProblemSeverity, SearchResultItem};
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::{BorderKind, Painter};
use crate::ui::core::style::{Color, Mod, Style as UiStyle};
use crate::views::doc;
use std::path::{Path, PathBuf};
use unicode_width::UnicodeWidthStr;

/// 列表至少要这么宽，右侧才分出代码预览。
const PREVIEW_MIN_INNER_WIDTH: u16 = 90;
/// 没有内容时的浮层宽度。
const EMPTY_WIDTH: u16 = 44;
/// 列表与预览之间的分隔线，两侧各留一格。
const PREVIEW_GAP: u16 = 3;

/// 浮层各部分的位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OverlayLayout {
    popup: UiRect,
    /// 标题以下的全部内容区。
    content: UiRect,
    list: UiRect,
    preview: Option<UiRect>,
}

/// 浮层里除列表外固定占用的行数：上下边框与标题；搜索另有输入行与统计行。
fn chrome_rows(kind: OverlayKind) -> u16 {
    match kind {
        OverlayKind::Search => 5,
        _ => 3,
    }
}

/// `rows` 是列表条数；`keep_full` 时占满最大高度，不随条数收缩。
fn overlay_layout(kind: OverlayKind, area: UiRect, rows: usize, keep_full: bool) -> OverlayLayout {
    let chrome = chrome_rows(kind);
    let max_h = (area.h.saturating_mul(70) / 100)
        .max(chrome + 1)
        .min(area.h);
    let with_preview = matches!(kind, OverlayKind::Search | OverlayKind::Locations);
    let percent = |p: u16| (u32::from(area.w) * u32::from(p) / 100) as u16;
    let width = if with_preview && percent(86) >= PREVIEW_MIN_INNER_WIDTH + 2 {
        percent(86)
    } else if rows == 0 && !with_preview {
        EMPTY_WIDTH
    } else {
        percent(70).max(EMPTY_WIDTH)
    }
    .min(area.w);
    let preview_fits = with_preview && width >= PREVIEW_MIN_INNER_WIDTH + 2;

    let height = if keep_full || (rows > 0 && preview_fits) {
        max_h
    } else {
        // 空列表留一行说明；搜索例外，它的统计行已经说明了情况。
        let least = usize::from(kind != OverlayKind::Search);
        let rows = rows.clamp(least, u16::MAX as usize) as u16;
        chrome.saturating_add(rows).min(max_h)
    };

    // 上边缘固定在最大高度居中时的位置，内容变多只往下长。
    let popup = UiRect::new(
        area.x + (area.w - width) / 2,
        area.y + (area.h - max_h) / 2,
        width,
        height,
    );
    let content = UiRect::new(
        popup.x + 1,
        popup.y + 2,
        popup.w.saturating_sub(2),
        popup.h.saturating_sub(3),
    );
    let head = chrome - 3;
    let list = UiRect::new(
        content.x,
        content.y + head,
        content.w,
        content.h.saturating_sub(head),
    );
    if !preview_fits || rows == 0 || list.h < 3 {
        return OverlayLayout {
            popup,
            content,
            list,
            preview: None,
        };
    }
    let list_w = (u32::from(list.w) * 45 / 100) as u16;
    OverlayLayout {
        popup,
        content,
        list: UiRect::new(list.x, list.y, list_w, list.h),
        preview: Some(UiRect::new(
            list.x + list_w + PREVIEW_GAP,
            list.y,
            list.w - list_w - PREVIEW_GAP,
            list.h,
        )),
    }
}

/// 列表里的一行：左侧若干段文字，右侧一段靠右对齐的位置说明。
#[derive(Default)]
struct Row {
    left: Vec<(String, UiStyle)>,
    right: String,
}

impl Row {
    fn text(mut self, text: impl Into<String>, style: UiStyle) -> Self {
        self.left.push((text.into(), style));
        self
    }

    fn at(mut self, location: String) -> Self {
        self.right = location;
        self
    }
}

/// 一类列表当前的滚动与选中状态。
struct ListState {
    len: usize,
    scroll: usize,
    selected: usize,
    empty_message: &'static str,
}

/// 预览要定位到的地方；`columns` 是需要标出的字节范围。
struct PreviewTarget {
    path: PathBuf,
    line: usize,
    columns: Option<(usize, usize)>,
}

impl Workbench {
    /// 居中 telescope 浮层：唯一活动的 picker。搜索结果 / 诊断 / 引用 / 符号 / code actions
    /// 都由它承载，关掉即消失，不占常驻屏幕空间。
    pub(super) fn paint_overlay(&mut self, painter: &mut Painter, area: UiRect) {
        let Some(kind) = self.store.state().ui.overlay.active else {
            self.close_overlay_frame();
            return;
        };
        let state = self.overlay_list_state(kind);
        // 边输入边搜时结果会反复清空再填满；搜索期间沿用上一帧的高度，避免来回跳。
        let was_full = self
            .frame_layout
            .overlay_area
            .is_some_and(|last| last.h > chrome_rows(kind));
        let keep_full = kind == OverlayKind::Search
            && (state.len > 0 || (was_full && self.store.state().search.searching));
        let layout = overlay_layout(kind, area, state.len, keep_full);
        self.frame_layout.overlay_area = Some(layout.popup);
        self.frame_layout.overlay_list_area = Some(layout.list);
        if layout.popup.is_empty() {
            return;
        }

        // 背后的界面压暗，注意力留给浮层。
        painter.style_rect(area, UiStyle::default().add_mod(Mod::DIM));

        let theme = &self.theme.core;
        painter.fill_rect(
            layout.popup,
            UiStyle::default().bg(theme.popup_bg).fg(theme.palette_fg),
        );
        painter.border(
            layout.popup,
            UiStyle::default().fg(theme.focus_border),
            BorderKind::Plain,
        );
        if layout.content.is_empty() {
            return;
        }
        self.paint_overlay_title(painter, &layout, kind, &state);
        if kind == OverlayKind::Search {
            self.paint_search_head(painter, layout.content);
        }

        self.sync_overlay_view_height(kind, layout.list.h);
        if state.len == 0 {
            painter.text_clipped(
                Pos::new(layout.list.x + 1, layout.list.y),
                state.empty_message,
                UiStyle::default().fg(self.theme.core.palette_muted_fg),
                layout.list,
            );
            return;
        }
        self.paint_overlay_list(painter, layout.list, kind, &state);
        if let Some(preview) = layout.preview {
            self.paint_overlay_preview(painter, preview, kind, state.selected);
        }
    }

    /// 浮层关闭后清掉上一帧的位置与预览缓存。
    pub(super) fn close_overlay_frame(&mut self) {
        if self.frame_layout.overlay_area.take().is_some() {
            self.frame_layout.overlay_list_area = None;
            self.preview.clear();
        }
    }

    fn overlay_list_state(&self, kind: OverlayKind) -> ListState {
        let state = self.store.state();
        let (len, scroll, selected, empty_message) = match kind {
            OverlayKind::Problems => (
                state.problems.items().len(),
                state.problems.scroll_offset(),
                state.problems.selected_index(),
                "No problems",
            ),
            OverlayKind::CodeActions => (
                state.code_actions.items().len(),
                state.code_actions.scroll_offset(),
                state.code_actions.selected_index(),
                "No code actions here",
            ),
            OverlayKind::Locations => (
                state.locations.items().len(),
                state.locations.scroll_offset(),
                state.locations.selected_index(),
                "No references",
            ),
            OverlayKind::Symbols => (
                state.symbols.items().len(),
                state.symbols.scroll_offset(),
                state.symbols.selected_index(),
                "No symbols",
            ),
            OverlayKind::Search => (
                state.search.items.len(),
                state.search.panel_view.scroll_offset,
                state.search.selected_index,
                "",
            ),
        };
        ListState {
            len,
            scroll: scroll.min(len),
            selected: selected.min(len.saturating_sub(1)),
            empty_message,
        }
    }

    fn sync_overlay_view_height(&mut self, kind: OverlayKind, height: u16) {
        match kind {
            OverlayKind::Problems => self.sync_problems_view_height(height),
            OverlayKind::CodeActions => self.sync_code_actions_view_height(height),
            OverlayKind::Locations => self.sync_locations_view_height(height),
            OverlayKind::Symbols => self.sync_symbols_view_height(height),
            OverlayKind::Search => self.sync_search_view_height(height),
        }
    }

    fn paint_overlay_title(
        &self,
        painter: &mut Painter,
        layout: &OverlayLayout,
        kind: OverlayKind,
        state: &ListState,
    ) {
        let theme = &self.theme.core;
        let row = UiRect::new(layout.content.x, layout.popup.y + 1, layout.content.w, 1);
        painter.text_clipped(
            Pos::new(row.x + 1, row.y),
            overlay_title(kind),
            UiStyle::default().fg(theme.header_fg).add_mod(Mod::BOLD),
            row,
        );
        if state.len > 0 {
            let position = format!("{}/{} ", state.selected + 1, state.len);
            let x = row.right().saturating_sub(position.width() as u16);
            painter.text_clipped(
                Pos::new(x, row.y),
                position,
                UiStyle::default().fg(theme.palette_muted_fg),
                row,
            );
        }
    }

    /// 搜索的输入行与统计行。
    fn paint_search_head(&self, painter: &mut Painter, area: UiRect) {
        let theme = &self.theme.core;
        let snapshot = self.store.state().search.snapshot();
        let prompt = " / ";
        painter.text_clipped(
            Pos::new(area.x, area.y),
            prompt,
            UiStyle::default().fg(theme.accent_fg),
            area,
        );
        let query_x = area.x + prompt.width() as u16;
        painter.text_clipped(
            Pos::new(query_x, area.y),
            snapshot.search_text,
            UiStyle::default().fg(theme.palette_fg).add_mod(Mod::BOLD),
            area,
        );
        // 输入恒在末尾，画一格反色当光标。
        painter.style_rect(
            UiRect::new(query_x + snapshot.search_text.width() as u16, area.y, 1, 1)
                .intersect(area),
            UiStyle::default().add_mod(Mod::REVERSE),
        );

        let summary = if snapshot.searching {
            format!(
                "Searching… {} files ({} with matches)",
                snapshot.files_searched, snapshot.files_with_matches
            )
        } else if let Some(err) = snapshot.last_error {
            format!("Error: {err}")
        } else if snapshot.total_matches > 0 {
            format!(
                "{} results in {} files",
                snapshot.total_matches, snapshot.file_count
            )
        } else if !snapshot.search_text.is_empty() {
            "No results".to_string()
        } else {
            "Type to search in all files".to_string()
        };
        let summary_row = UiRect::new(area.x, area.y + 1, area.w, 1).intersect(area);
        let muted = UiStyle::default().fg(theme.palette_muted_fg);
        let hint = "Enter open · Space fold · Esc close ";
        let needed = summary.width() + hint.width() + 3;
        painter.text_clipped(
            Pos::new(area.x + 1, summary_row.y),
            summary,
            muted,
            summary_row,
        );
        if !snapshot.items.is_empty() && needed <= area.w as usize {
            let x = area.right() - hint.width() as u16;
            painter.text_clipped(Pos::new(x, summary_row.y), hint, muted, summary_row);
        }
    }

    fn paint_overlay_list(
        &mut self,
        painter: &mut Painter,
        area: UiRect,
        kind: OverlayKind,
        state: &ListState,
    ) {
        for (y, index) in (area.y..area.bottom()).zip(state.scroll..state.len) {
            let row = match kind {
                OverlayKind::Problems => self.problem_row(index),
                OverlayKind::CodeActions => self.code_action_row(index),
                OverlayKind::Locations => self.location_row(index),
                OverlayKind::Symbols => self.symbol_row(index),
                OverlayKind::Search => self.search_row(index),
            };
            let Some(row) = row else {
                continue;
            };
            self.paint_overlay_row(
                painter,
                UiRect::new(area.x, y, area.w, 1),
                row,
                index == state.selected,
            );
        }
    }

    fn paint_overlay_row(&self, painter: &mut Painter, area: UiRect, row: Row, selected: bool) {
        let theme = &self.theme.core;
        // 选中底色与弱化文字常是同一种灰，选中时弱化文字要换成正文色才看得见。
        let muted = theme.palette_muted_fg;
        let visible = |style: UiStyle| match style.fg {
            Some(fg) if selected && fg == muted => style.fg(theme.palette_selected_fg),
            _ => style,
        };
        if selected {
            painter.fill_rect(
                area,
                UiStyle::default()
                    .bg(theme.palette_selected_bg)
                    .fg(theme.palette_selected_fg),
            );
            painter.text_clipped(
                Pos::new(area.x, area.y),
                "\u{258E}",
                UiStyle::default().fg(theme.focus_border),
                area,
            );
        }

        let mut right_edge = area.right();
        if !row.right.is_empty() {
            // 位置说明最多占一半，留地方给正文。
            let label = keep_tail(&row.right, (area.w / 2) as usize);
            right_edge = right_edge.saturating_sub(label.width() as u16 + 1);
            painter.text_clipped(
                Pos::new(right_edge, area.y),
                label,
                visible(UiStyle::default().fg(muted)),
                area,
            );
            right_edge = right_edge.saturating_sub(1);
        }
        let clip = UiRect::new(area.x, area.y, right_edge.saturating_sub(area.x), 1);
        let mut x = area.x + 1;
        for (text, style) in row.left {
            let width = text.width().min(u16::MAX as usize) as u16;
            painter.text_clipped(Pos::new(x, area.y), text, visible(style), clip);
            x = x.saturating_add(width);
            if x >= clip.right() {
                break;
            }
        }
    }

    fn problem_row(&self, index: usize) -> Option<Row> {
        let theme = &self.theme.core;
        let item = self.store.state().problems.items().get(index)?;
        let (icon, color) = match item.severity {
            ProblemSeverity::Error => ("✕ ", theme.error_fg),
            ProblemSeverity::Warning => ("▲ ", theme.warning_fg),
            ProblemSeverity::Information | ProblemSeverity::Hint => ("· ", theme.palette_muted_fg),
        };
        // 多行消息压成一行，否则换行后的内容会丢掉。
        let message = item
            .message
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Some(
            Row::default()
                .text(icon, UiStyle::default().fg(color))
                .text(message, UiStyle::default().fg(theme.palette_fg))
                .at(self.location_label(&item.path, item.range.start_line, item.range.start_col)),
        )
    }

    fn location_row(&self, index: usize) -> Option<Row> {
        let item = self.store.state().locations.items().get(index)?;
        // 文件名和行号最要紧，放在前面；目录靠右，放不下时先截它。
        let name = item.path.file_name().unwrap_or_default().to_string_lossy();
        let position = format!("{name}:{}:{}", item.line + 1, item.column + 1);
        let folder = item.path.parent().map(|dir| self.relative_label(dir));
        Some(
            Row::default()
                .text(position, UiStyle::default().fg(self.theme.core.accent_fg))
                .at(folder.unwrap_or_default()),
        )
    }

    fn code_action_row(&self, index: usize) -> Option<Row> {
        let theme = &self.theme.core;
        let action = self.store.state().code_actions.items().get(index)?;
        let style = if action.is_preferred {
            UiStyle::default().fg(theme.accent_fg).add_mod(Mod::BOLD)
        } else {
            UiStyle::default().fg(theme.palette_fg)
        };
        Some(Row::default().text(action.title.clone(), style))
    }

    fn symbol_row(&self, index: usize) -> Option<Row> {
        let theme = &self.theme.core;
        let item = self.store.state().symbols.items().get(index)?;
        let muted = UiStyle::default().fg(theme.palette_muted_fg);
        let mut row = Row::default()
            .text("  ".repeat(item.level.min(32)), muted)
            .text(format!("{} ", symbol_kind_label(item.kind)), muted)
            .text(item.name.clone(), UiStyle::default().fg(theme.palette_fg));
        if let Some(detail) = item.detail.as_deref().filter(|s| !s.is_empty()) {
            row = row.text(format!(" {detail}"), muted);
        }
        Some(row.at(self.location_label(&item.path, item.line, item.column)))
    }

    fn search_row(&mut self, index: usize) -> Option<Row> {
        let search = &self.store.state().search;
        let theme = &self.theme.core;
        let muted = UiStyle::default().fg(theme.palette_muted_fg);
        match *search.items.get(index)? {
            SearchResultItem::FileHeader { file_index } => {
                let file = search.files.get(file_index)?;
                let icon = if file.expanded { "▾ " } else { "▸ " };
                Some(
                    Row::default()
                        .text(icon, muted)
                        .text(
                            self.relative_label(&file.path),
                            UiStyle::default().fg(theme.accent_fg),
                        )
                        .at(file.matches.len().to_string()),
                )
            }
            SearchResultItem::MatchLine {
                file_index,
                match_index,
            } => {
                let file = search.files.get(file_index)?;
                let mat = file.matches.get(match_index)?;
                let row = Row::default().text(format!("  {:>4}  ", mat.line + 1), muted);
                let base = UiStyle::default().fg(theme.palette_fg);
                Some(
                    match self
                        .preview
                        .match_text(search.active_search_id, &file.path, mat)
                    {
                        Some(found) => row
                            .text(&found.text[..found.start], base)
                            .text(
                                &found.text[found.start..found.end],
                                base.bg(theme.search_match_bg).add_mod(Mod::BOLD),
                            )
                            .text(&found.text[found.end..], base),
                        None => row.text(format!("col {}", mat.col + 1), muted),
                    },
                )
            }
        }
    }

    fn preview_target(&self, kind: OverlayKind, selected: usize) -> Option<PreviewTarget> {
        let state = self.store.state();
        match kind {
            OverlayKind::Locations => {
                let item = state.locations.items().get(selected)?;
                Some(PreviewTarget {
                    path: item.path.clone(),
                    line: item.line as usize,
                    columns: None,
                })
            }
            OverlayKind::Search => {
                let (file_index, match_index) = match *state.search.items.get(selected)? {
                    SearchResultItem::FileHeader { file_index } => (file_index, 0),
                    SearchResultItem::MatchLine {
                        file_index,
                        match_index,
                    } => (file_index, match_index),
                };
                let file = state.search.files.get(file_index)?;
                let mat = file.matches.get(match_index)?;
                Some(PreviewTarget {
                    path: file.path.clone(),
                    line: mat.line,
                    columns: Some((mat.col, mat.col + mat.end.saturating_sub(mat.start))),
                })
            }
            _ => None,
        }
    }

    fn paint_overlay_preview(
        &mut self,
        painter: &mut Painter,
        area: UiRect,
        kind: OverlayKind,
        selected: usize,
    ) {
        let theme = &self.theme.core;
        painter.vline(
            Pos::new(area.x - 2, area.y),
            area.h,
            '│',
            UiStyle::default().fg(theme.separator),
        );
        let Some(target) = self.preview_target(kind, selected) else {
            return;
        };
        painter.text_clipped(
            Pos::new(area.x, area.y),
            self.relative_label(&target.path),
            UiStyle::default().fg(theme.header_fg).add_mod(Mod::BOLD),
            area,
        );

        let editor = &self.store.state().editor;
        let tab_size = editor.config.tab_size;
        let open_tab = editor
            .panes
            .iter()
            .flat_map(|pane| &pane.tabs)
            .find(|tab| tab.path.as_deref() == Some(target.path.as_path()));
        let code = UiRect::new(area.x, area.y + 1, area.w, area.h - 1);
        let (first, lines) =
            self.preview
                .lines_around(&target.path, target.line, code.h as usize, open_tab);
        if lines.is_empty() {
            painter.text_clipped(
                Pos::new(code.x, code.y),
                "Preview unavailable",
                UiStyle::default().fg(theme.palette_muted_fg),
                code,
            );
            return;
        }

        let number_w = (first + lines.len()).to_string().len();
        for (i, line) in lines.iter().enumerate() {
            let y = code.y + i as u16;
            let row = UiRect::new(code.x, y, code.w, 1);
            let is_target = first + i == target.line;
            let number_color = if is_target {
                painter.fill_rect(row, UiStyle::default().bg(theme.preview_line_bg()));
                theme.header_fg
            } else {
                theme.palette_muted_fg
            };
            painter.text_clipped(
                Pos::new(row.x, y),
                format!("{:>number_w$} ", first + i + 1),
                UiStyle::default().fg(number_color),
                row,
            );
            let text = UiRect::new(
                row.x + number_w as u16 + 1,
                y,
                row.w.saturating_sub(number_w as u16 + 1),
                1,
            );
            doc::paint_doc_line(
                painter,
                Pos::new(text.x, y),
                text.w,
                doc::DocPaintLineParams {
                    line,
                    theme,
                    base_style: UiStyle::default().fg(theme.palette_fg),
                    clip: text,
                    horiz_offset: 0,
                    tab_size,
                },
            );
            if let Some((start, end)) = target.columns.filter(|_| is_target) {
                let color = theme.search_current_match_bg;
                paint_match(painter, text, &line.text, start, end, tab_size, color);
            }
        }
    }

    fn relative_label(&self, path: &Path) -> String {
        path.strip_prefix(&self.store.state().workspace_root)
            .unwrap_or(path)
            .display()
            .to_string()
    }

    fn location_label(&self, path: &Path, line: u32, column: u32) -> String {
        format!("{}:{}:{}", self.relative_label(path), line + 1, column + 1)
    }
}

/// 给一行里 `start..end` 这段字节铺上底色，文字颜色不变。
fn paint_match(
    painter: &mut Painter,
    area: UiRect,
    text: &str,
    start: usize,
    end: usize,
    tab_size: u8,
    color: Color,
) {
    let (Some(before), Some(through)) = (text.get(..start), text.get(..end)) else {
        return;
    };
    let x0 = doc::line_width_with_tabs(before, tab_size) as u16;
    let x1 = doc::line_width_with_tabs(through, tab_size) as u16;
    let rect = UiRect::new(
        area.x.saturating_add(x0),
        area.y,
        x1.saturating_sub(x0).max(1),
        1,
    );
    painter.style_rect(rect.intersect(area), UiStyle::default().bg(color));
}

fn overlay_title(kind: OverlayKind) -> &'static str {
    match kind {
        OverlayKind::Search => "Search",
        OverlayKind::Problems => "Diagnostics",
        OverlayKind::CodeActions => "Code Actions",
        OverlayKind::Locations => "References",
        OverlayKind::Symbols => "Symbols",
    }
}

fn symbol_kind_label(kind: u32) -> &'static str {
    match kind {
        1 => "file",
        2 => "mod",
        3 => "ns",
        4 => "pkg",
        5 => "class",
        6 => "method",
        7 => "prop",
        8 => "field",
        9 => "ctor",
        10 => "enum",
        11 => "iface",
        12 => "fn",
        13 => "var",
        14 => "const",
        15 => "str",
        16 => "num",
        17 => "bool",
        18 => "array",
        19 => "obj",
        20 => "key",
        21 => "null",
        22 => "enum_member",
        23 => "struct",
        24 => "event",
        25 => "op",
        26 => "type",
        _ => "?",
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/overlay.rs"]
mod tests;
