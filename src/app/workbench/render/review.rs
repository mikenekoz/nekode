use super::super::state::MAX_REVIEWED_FILES;
use super::super::Workbench;
use crate::core::text_window::truncate_to_width;
use crate::core::Command;
use crate::ui::backend::Backend;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::views::{count_labels, is_side_by_side, paint_counts, ReviewPainter};
use unicode_width::UnicodeWidthStr;

/// 至少这么宽才在右边列出文件。
const LIST_MIN_WIDTH: u16 = 100;
const LIST_WIDTH: u16 = 36;

impl Workbench {
    /// 审阅改动，占满状态栏以上的地方。
    pub(super) fn render_review(&mut self, backend: &mut dyn Backend, area: Rect) {
        let (title, below) = area.split_top(1);
        let list_width = match area.w >= LIST_MIN_WIDTH {
            true => LIST_WIDTH.min(area.w / 4),
            false => 0,
        };
        let (body, list) = below.split_left(below.w - list_width);
        self.review
            .set_space(is_side_by_side(body.w), body.w, body.h.into());

        let review = &self.review;
        let files: Vec<_> = review.files().collect();
        let current = review.current.map(|(file, _)| file);
        let current = current.or_else(|| review.file_at_top());
        // 正在看的文件总在列表里看得见。
        let list_top = current.unwrap_or(0) + 1;
        let list_top = list_top.saturating_sub(list.h.into());
        self.frame_layout.review_body = Some(body);
        self.frame_layout.review_list = (!list.is_empty()).then_some(list);
        self.frame_layout.review_list_top = list_top;

        let theme = &self.theme.core;
        let base = Style::default().bg(theme.tab_bar_bg).fg(theme.palette_fg);
        let muted = base.fg(theme.palette_muted_fg);
        let mut painter = Painter::new();
        painter.fill_rect(title, base);
        let summary = match files.len() {
            0 => String::new(),
            1 => "1 file  ".to_string(),
            MAX_REVIEWED_FILES => format!("first {MAX_REVIEWED_FILES} files  "),
            count => format!("{count} files  "),
        };
        let counts = files.iter().map(|file| file.counts());
        let total = counts.fold((0, 0), |sum, (added, removed)| {
            (sum.0 + added, sum.1 + removed)
        });
        let total = count_labels(theme, total);
        let bold = base.fg(theme.header_fg).add_mod(Mod::BOLD);
        let mut x = title.x;
        let mut write = |text: &str, style, room: u16| {
            let room = Rect::new(x, title.y, room.min(title.right().saturating_sub(x)), 1);
            painter.text_clipped(Pos::new(x, title.y), text, style, room);
            x += (text.width() as u16).min(room.w);
        };
        match &self.store.state().viewing {
            Some(viewing) => {
                let commit = &viewing.commit;
                write(&format!(" {}  ", commit.short), bold, u16::MAX);
                // 标题再长也要留出地方写改了多少；完整的在说明里。
                let counts = total.iter().map(|(text, _)| text.width() + 1);
                let rest = summary.width() + counts.sum::<usize>() + 2;
                let room = title
                    .w
                    .saturating_sub(rest as u16 + commit.short.width() as u16 + 3);
                let text = keep_head(&commit.subject, room.into());
                write(&text, base, room);
                write("  ", base, u16::MAX);
            }
            None => write(" Uncommitted changes  ", bold, u16::MAX),
        }
        write(&summary, muted, u16::MAX);
        let rest = Rect::new(x, title.y, title.right().saturating_sub(x), 1);
        let end = paint_counts(&mut painter, rest, &total, base);
        let hint = self.review_hint();
        let hint_x = title.right().saturating_sub(hint.width() as u16);
        if hint_x > end + 2 {
            painter.text_clipped(Pos::new(hint_x, title.y), hint, muted, title);
        }

        let view = ReviewPainter {
            about: &review.about,
            files,
            is_read_only: review.is_of_commit(),
            side_by_side: review.side_by_side,
            skip: review.skip,
            tab_size: self.store.state().editor.config.tab_size,
            current: review.current,
            folds: &review.folds,
            selection: review.selection(),
            notes: &self.store.state().notes,
            theme,
        };
        let marks = view.paint(&mut painter, body, &review.rows, review.top);
        if !list.is_empty() {
            view.paint_list(&mut painter, list, list_top, current);
        }
        if view.files.is_empty() {
            let text = match (&review.failure, review.is_loaded) {
                (Some(reason), _) => reason.as_str(),
                (None, true) if review.is_of_commit() => "This commit changes no files",
                (None, true) => "No uncommitted changes",
                (None, false) => "Reading changes…",
            };
            let x = body.x + body.w.saturating_sub(text.width() as u16) / 2;
            let style = Style::default().fg(theme.palette_muted_fg);
            painter.text_clipped(Pos::new(x, body.y + body.h / 3), text, style, body);
        }
        backend.draw(area, painter.cmds());
        self.frame_layout.review_notes = marks;
    }

    /// 标题栏右边的按键说明，正在选行时换一套。
    fn review_hint(&self) -> String {
        let note = self.key_label_for(&Command::AddNote);
        let note = note.map_or(String::new(), |key| format!("{key} note · "));
        if !self.review.is_selecting() {
            let other = match self.review.is_of_commit() {
                true => "m message",
                false => "r revert",
            };
            return format!("n/p change · v select · {note}Enter open · {other} · Esc close ");
        }
        let side = match self.review.side_by_side {
            true => "h/l side · ",
            false => "",
        };
        format!("j/k extend · o other end · {side}{note}Esc cancel ")
    }
}

/// 太宽时截掉后面，补上省略号。
fn keep_head(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_string();
    }
    let end = truncate_to_width(text, width.saturating_sub(1));
    format!("{}…", &text[..end])
}
