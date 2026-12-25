use super::super::state::is_picture;
use super::super::Workbench;
use super::{highlight_matches, paint_popup};
use crate::core::text_window::{column_of, keep_tail};
use crate::core::Command;
use crate::kernel::notes::Place;
use crate::kernel::{ListPanel, OverlayKind, SearchResultItem};
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::{BorderKind, Painter};
use crate::ui::core::style::{Color, Mod, Style as UiStyle};
use crate::views::doc::paint_doc_line;
use crate::views::{count_cites, place_label, severity_color, severity_icon, single_line};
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

/// 浮层里除列表外固定占用的行数：上下边框与标题；能输入的另有输入行，搜索还有统计行。
fn chrome_rows(kind: OverlayKind) -> u16 {
    match kind {
        OverlayKind::Search => 5,
        OverlayKind::Files | OverlayKind::Notes => 4,
        _ => 3,
    }
}

/// `rows` 是列表条数；`keep_full` 时占满最大高度，不随条数收缩。
fn overlay_layout(kind: OverlayKind, area: UiRect, rows: usize, keep_full: bool) -> OverlayLayout {
    let chrome = chrome_rows(kind);
    let max_h = (area.h.saturating_mul(70) / 100)
        .max(chrome + 1)
        .min(area.h);
    let with_preview = matches!(
        kind,
        OverlayKind::Search | OverlayKind::Files | OverlayKind::Locations
    );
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

/// 预览要定位到的地方。没有行号时从头显示，不标出哪一行；`columns` 是需要标出的字节范围。
struct PreviewTarget {
    path: PathBuf,
    line: Option<usize>,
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
        let keep_full = match kind {
            OverlayKind::Search => {
                state.len > 0 || (was_full && self.store.state().search.searching)
            }
            OverlayKind::Files => true,
            _ => false,
        };
        let layout = overlay_layout(kind, area, state.len, keep_full);
        self.frame_layout.overlay_area = Some(layout.popup);
        self.frame_layout.overlay_list_area = Some(layout.list);
        if layout.popup.is_empty() {
            return;
        }

        // 背后的界面压暗，注意力留给浮层。
        painter.style_rect(area, UiStyle::default().add_mod(Mod::DIM));

        let theme = &self.theme.core;
        paint_popup(painter, theme, layout.popup);
        painter.border(
            layout.popup,
            UiStyle::default().fg(theme.focus_border),
            BorderKind::Plain,
        );
        if layout.content.is_empty() {
            return;
        }
        self.paint_overlay_title(painter, &layout, kind, &state);
        match kind {
            OverlayKind::Search => self.paint_search_head(painter, layout.content),
            OverlayKind::Files => {
                let query = &self.store.state().file_finder.query;
                self.paint_query(painter, layout.content, query, "File name, or name:line");
            }
            OverlayKind::Notes => self.paint_notes_hint(painter, layout.content),
            _ => {}
        }

        if layout.list.h > 0 {
            self.render_cache.overlay_height.set((kind, layout.list.h));
        }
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
        let list = self.store.state().overlay_list(kind);
        let len = list.row_count();
        ListState {
            len,
            scroll: list.scroll_offset().min(len),
            selected: list.selected_index().min(len.saturating_sub(1)),
            empty_message: match kind {
                OverlayKind::Problems => "No problems",
                OverlayKind::CodeActions => "No code actions here",
                OverlayKind::Locations if self.store.state().awaited_question().is_some() => {
                    "The language server is still loading…"
                }
                OverlayKind::Locations => "No references",
                OverlayKind::Symbols => "No symbols",
                OverlayKind::Files if self.store.state().file_finder.scanning => "Listing files…",
                OverlayKind::Files => "No matching files",
                OverlayKind::Search => "",
                OverlayKind::Notes => "No notes yet",
            },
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

    /// 浮层的输入行；还没有输入时显示 `hint`。
    fn paint_query(&self, painter: &mut Painter, area: UiRect, query: &str, hint: &str) {
        let theme = &self.theme.core;
        let prompt = " / ";
        painter.text_clipped(
            Pos::new(area.x, area.y),
            prompt,
            UiStyle::default().fg(theme.accent_fg),
            area,
        );
        let x = area.x + prompt.width() as u16;
        let (text, style) = match query {
            "" => (hint, UiStyle::default().fg(theme.palette_muted_fg)),
            query => {
                let style = UiStyle::default().fg(theme.palette_fg);
                (query, style.add_mod(Mod::BOLD))
            }
        };
        painter.text_clipped(Pos::new(x, area.y), text, style, area);
        // 输入恒在末尾，画一格反色当光标。
        painter.style_rect(
            UiRect::new(x + query.width() as u16, area.y, 1, 1).intersect(area),
            UiStyle::default().add_mod(Mod::REVERSE),
        );
    }

    /// 搜索的输入行与统计行。
    fn paint_search_head(&self, painter: &mut Painter, area: UiRect) {
        let theme = &self.theme.core;
        let search = &self.store.state().search;
        self.paint_query(painter, area, &search.query, "Type to search in all files");

        let summary = if search.searching {
            format!("Searching… {} files", search.files_searched)
        } else if let Some(err) = &search.last_error {
            err.clone()
        } else if !search.files.is_empty() {
            let count = |n: usize, one: &str, many: &str| {
                format!("{n} {}", if n == 1 { one } else { many })
            };
            let results = count(search.total_matches(), "result", "results");
            let files = count(search.files.len(), "file", "files");
            match search.is_truncated {
                true => format!("First {results} in {files}, type more to narrow"),
                false => format!("{results} in {files}"),
            }
        } else if !search.query.is_empty() {
            "No results".to_string()
        } else {
            String::new()
        };
        let summary_row = UiRect::new(area.x, area.y + 1, area.w, 1).intersect(area);
        let muted = UiStyle::default().fg(theme.palette_muted_fg);
        let hint = "Enter open · Tab fold · Esc close ";
        let needed = summary.width() + hint.width() + 3;
        painter.text_clipped(
            Pos::new(area.x + 1, summary_row.y),
            summary,
            muted,
            summary_row,
        );
        if search.list.row_count() > 0 && needed <= area.w as usize {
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
                OverlayKind::Files => self.file_row(index),
                OverlayKind::Notes => self.note_row(index),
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
        let icon = format!("{} ", severity_icon(item.severity));
        let color = severity_color(theme, item.severity);
        Some(
            Row::default()
                .text(icon, UiStyle::default().fg(color))
                .text(
                    single_line(&item.message),
                    UiStyle::default().fg(theme.palette_fg),
                )
                .at(self.location_label(&item.path, item.range.start_line, item.range.start_col)),
        )
    }

    fn location_row(&self, index: usize) -> Option<Row> {
        let item = self.store.state().locations.items().get(index)?;
        // 文件名和行号最要紧，放在前面；目录靠右，放不下时先截它。
        let name = item.path.file_name().unwrap_or_default().to_string_lossy();
        let position = format!("{name}:{}:{}", item.line + 1, item.column + 1);
        let folder = item
            .path
            .parent()
            .map(|dir| self.store.state().relative_label(dir));
        Some(
            Row::default()
                .text(position, UiStyle::default().fg(self.theme.core.accent_fg))
                .at(folder.unwrap_or_default()),
        )
    }

    /// 文件名在前，目录跟在后面。
    fn file_row(&self, index: usize) -> Option<Row> {
        let theme = &self.theme.core;
        let file = self.store.state().file_finder.list.items().get(index)?;
        let name_start = file.path.rfind('/').map_or(0, |slash| slash + 1);
        let (folder, name) = file.path.split_at(name_start);
        let matched = UiStyle::default().fg(theme.accent_fg).add_mod(Mod::BOLD);
        let parts = |text, offset, color| {
            let base = UiStyle::default().fg(color);
            highlight_matches(text, offset, &file.positions, base, matched)
        };
        let mut row = Row::default();
        for (text, style) in parts(name, name_start, theme.palette_fg) {
            row = row.text(text, style);
        }
        if !folder.is_empty() {
            row = row.text("  ", matched);
            for (text, style) in parts(folder.trim_end_matches('/'), 0, theme.palette_muted_fg) {
                row = row.text(text, style);
            }
        }
        Some(row)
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
        match *search.list.items().get(index)? {
            SearchResultItem::FileHeader { file_index } => {
                let file = search.files.get(file_index)?;
                let icon = if file.expanded { "▾ " } else { "▸ " };
                Some(
                    Row::default()
                        .text(icon, muted)
                        .text(
                            self.store.state().relative_label(&file.path),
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
                let found = file.matches.get(match_index)?;
                let (start, end) = (found.highlight.start, found.highlight.end);
                let base = UiStyle::default().fg(theme.palette_fg);
                let hit = base.bg(theme.search_match_bg).add_mod(Mod::BOLD);
                Some(
                    Row::default()
                        .text(format!("  {:>4}  ", found.at.line + 1), muted)
                        .text(&found.text[..start], base)
                        .text(&found.text[start..end], hit)
                        .text(&found.text[end..], base),
                )
            }
        }
    }

    fn paint_notes_hint(&self, painter: &mut Painter, area: UiRect) {
        let hint = match self.store.state().notes.is_empty() {
            true => match self.key_label_for(&Command::AddNote) {
                Some(key) => format!("Select code and press {key} to write one"),
                None => String::new(),
            },
            false => {
                "Enter jump · e edit · d delete · y copy all · D delete all · Esc close".to_string()
            }
        };
        let muted = UiStyle::default().fg(self.theme.core.palette_muted_fg);
        painter.text_clipped(Pos::new(area.x + 1, area.y), hint, muted, area);
    }

    /// 一条批注的意见和位置；有几处代码时，下面每处再占一行。
    fn note_row(&self, index: usize) -> Option<Row> {
        let theme = &self.theme.core;
        let state = self.store.state();
        let row = state.notes.list.items().get(index)?;
        let note = state.notes.get(row.id)?;
        let label = |place: &Place| place_label(place, &state.place_label(place));
        let color = |place: &Place| match place.is_changed {
            true => theme.warning_fg,
            false => theme.palette_muted_fg,
        };
        if let Some(index) = row.place {
            let place = note.places.get(index)?;
            let number = UiStyle::default().fg(theme.accent_fg);
            let row = Row::default().text(format!("   [{}] ", index + 1), number);
            return Some(row.text(label(place), UiStyle::default().fg(color(place))));
        }

        let before = state.notes.all().iter().take_while(|n| n.id != note.id);
        let number = before.filter(|note| !note.is_draft).count() + 1;
        let (number, style) = match note.is_draft {
            true => (
                "Draft  ".to_string(),
                UiStyle::default().fg(theme.warning_fg),
            ),
            false => (
                format!("{number}. "),
                UiStyle::default().fg(theme.accent_fg),
            ),
        };
        let row = Row::default().text(number, style);
        let row = row.text(note.text.as_str(), UiStyle::default().fg(theme.palette_fg));
        Some(match note.places.as_slice() {
            [place] => row.at(label(place)),
            [] => row.at("no code".to_string()),
            places => row.at(count_cites(places.len())),
        })
    }

    fn preview_target(&self, kind: OverlayKind, selected: usize) -> Option<PreviewTarget> {
        let state = self.store.state();
        match kind {
            OverlayKind::Locations => {
                let item = state.locations.items().get(selected)?;
                Some(PreviewTarget {
                    path: item.path.clone(),
                    line: Some(item.line as usize),
                    columns: None,
                })
            }
            OverlayKind::Search => {
                let (file_index, match_index) = match *state.search.list.items().get(selected)? {
                    SearchResultItem::FileHeader { file_index } => (file_index, 0),
                    SearchResultItem::MatchLine {
                        file_index,
                        match_index,
                    } => (file_index, match_index),
                };
                let file = state.search.files.get(file_index)?;
                let found = file.matches.get(match_index)?.at;
                Some(PreviewTarget {
                    path: file.path.clone(),
                    line: Some(found.line),
                    columns: Some((found.col, found.col + found.end - found.start)),
                })
            }
            OverlayKind::Files => {
                let file = state.file_finder.list.items().get(selected)?;
                let position = state.file_finder.position();
                Some(PreviewTarget {
                    path: state.workspace_root.join(&file.path),
                    line: position.map(|(line, _)| line.saturating_sub(1)),
                    columns: None,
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
            self.store.state().relative_label(&target.path),
            UiStyle::default().fg(theme.header_fg).add_mod(Mod::BOLD),
            area,
        );

        let code = UiRect::new(area.x, area.y + 1, area.w, area.h - 1);
        if is_picture(&target.path) {
            self.frame_layout.preview_picture = Some((target.path, code));
            return;
        }

        let editor = &self.store.state().editor;
        let tab_size = editor.config.tab_size;
        let open_tab = editor
            .pane
            .tabs
            .iter()
            .find(|tab| tab.path.as_deref() == Some(target.path.as_path()));
        let (first, lines) = self.preview.lines_around(
            &target.path,
            target.line.unwrap_or(0),
            code.h as usize,
            open_tab,
        );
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
            let is_target = Some(first + i) == target.line;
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
            let base = UiStyle::default().fg(theme.palette_fg);
            paint_doc_line(painter, text, line, 0, tab_size, theme, base);
            if let Some((start, end)) = target.columns.filter(|_| is_target) {
                let color = theme.search_current_match_bg;
                paint_match(painter, text, &line.text, start, end, tab_size, color);
            }
        }
    }

    fn location_label(&self, path: &Path, line: u32, column: u32) -> String {
        format!(
            "{}:{}:{}",
            self.store.state().relative_label(path),
            line + 1,
            column + 1
        )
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
    let x0 = column_of(before, usize::MAX, tab_size) as u16;
    let x1 = column_of(through, usize::MAX, tab_size) as u16;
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
        OverlayKind::Files => "Open File",
        OverlayKind::Problems => "Diagnostics",
        OverlayKind::CodeActions => "Code Actions",
        OverlayKind::Locations => "References",
        OverlayKind::Symbols => "Symbols",
        OverlayKind::Notes => "Notes",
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
