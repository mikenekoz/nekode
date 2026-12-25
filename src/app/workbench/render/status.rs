use super::super::commit::Code;
use super::super::Workbench;
use crate::core::text_window::truncate_to_width;
use crate::core::vim::{VimMode, VisualKind};
use crate::core::Command;
use crate::kernel::editor::{DiskState, EditorTabState};
use crate::kernel::language::{IndentUnit, LanguageId};
use crate::kernel::lsp_status::{LspServerPhase, LspServerStatus};
use crate::kernel::ProblemSeverity;
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Style as UiStyle};
use crate::views::{severity_color, severity_icon};
use unicode_width::UnicodeWidthStr;

/// 状态栏上的一段信息。放不下时按 `rank` 从大到小依次舍弃，0 始终保留；
/// 还是放不下，就缩短左边最后一段。
struct Segment {
    text: String,
    color: Color,
    rank: u8,
}

/// 任务说明可能很长（文件路径、crate 名），超过就截断，别把其他信息挤掉。
const MAX_TASK_WIDTH: usize = 36;

impl Workbench {
    /// 状态栏：左侧是语言、语言服务器和问题数，右侧是缩进、光标位置和入口提示。
    /// 命令行激活时整条状态栏由 `:` 命令行覆盖（见 layout）。
    pub(super) fn paint_status(&self, painter: &mut Painter, area: UiRect) {
        if area.is_empty() {
            return;
        }
        let theme = &self.theme.core;
        let base = UiStyle::default().bg(theme.statusbar_bg);
        painter.fill_rect(area, base.fg(theme.palette_fg));

        let tab = self.active_editor_tab();
        let mut left = match &self.store.state().ui.notice {
            Some(notice) => vec![Segment {
                text: notice.text.clone(),
                color: match notice.is_error {
                    true => theme.error_fg,
                    false => theme.palette_fg,
                },
                rank: 0,
            }],
            None => self.status_left(tab),
        };
        left.splice(..0, self.waiting_segment());
        left.splice(..0, self.commit_segments());
        left.splice(..0, self.vim_segments());
        let mut right = self.status_right(tab);
        while segments_width(&left) + segments_width(&right) + 1 > area.w as usize {
            let rank = left.iter().chain(&right).map(|segment| segment.rank).max();
            let Some(rank) = rank.filter(|rank| *rank > 0) else {
                break;
            };
            left.retain(|segment| segment.rank != rank);
            right.retain(|segment| segment.rank != rank);
        }
        let taken = segments_width(&left) + segments_width(&right) + 1;
        let excess = taken.saturating_sub(area.w.into());
        if let Some(last) = left.last_mut().filter(|_| excess > 0) {
            let width = last.text.width().saturating_sub(excess);
            shorten(&mut last.text, width);
        }

        let mut paint = |mut x: u16, segments: Vec<Segment>| {
            for segment in segments {
                let style = base.fg(segment.color);
                painter.text_clipped(Pos::new(x, area.y), segment.text.as_str(), style, area);
                x = x.saturating_add((segment.text.width() + SEGMENT_GAP) as u16);
            }
        };
        let right_x = area.right().saturating_sub(segments_width(&right) as u16);
        paint(area.x + 1, left);
        paint(right_x.max(area.x), right);
    }

    /// 看的是哪次提交，它的代码到齐了没有。一直写着，免得和现在的代码弄混，也知道在等什么。
    fn commit_segments(&self) -> Vec<Segment> {
        let theme = &self.theme.core;
        let segment = |text, color| Segment {
            text,
            color,
            rank: 0,
        };
        let viewing = self.store.state().viewing.as_ref();
        let viewing = viewing.map(|viewing| {
            let text = format!("@{} read-only", viewing.commit.short);
            segment(text, theme.accent_fg)
        });
        let code = match &self.commit.code {
            Code::Ready => None,
            Code::Copying(step) => Some(segment(step.clone(), theme.header_fg)),
            Code::Failed(_) => Some(segment("code unavailable".to_string(), theme.warning_fg)),
        };
        let opening = self.commit.opening.as_ref();
        let opening = opening.map(|name| segment(format!("Opening {name}…"), theme.header_fg));
        viewing.into_iter().chain(code).chain(opening).collect()
    }

    /// 服务器还在加载，跳转要等一会儿。进度就写在后面。
    fn waiting_segment(&self) -> Option<Segment> {
        let question = self.store.state().awaited_question()?;
        (question.command == Command::LspDefinition).then(|| Segment {
            text: "Will jump when loaded".to_string(),
            color: self.theme.core.accent_fg,
            rank: 0,
        })
    }

    /// vim 处在什么模式、正在往哪里录宏。
    fn vim_segments(&self) -> Vec<Segment> {
        let theme = &self.theme.core;
        let Some(mode) = self.vim_mode() else {
            return Vec::new();
        };
        let (name, color) = match mode {
            VimMode::Normal => ("NORMAL", theme.accent_fg),
            VimMode::Insert => ("INSERT", theme.added_fg),
            VimMode::Visual(VisualKind::Char) => ("VISUAL", theme.warning_fg),
            VimMode::Visual(VisualKind::Line) => ("V-LINE", theme.warning_fg),
        };
        let segment = |text, color| Segment {
            text,
            color,
            rank: 0,
        };
        let recording = self.vim.recording();
        let recording = recording.map(|name| segment(format!("REC @{name}"), theme.error_fg));
        [segment(name.to_string(), color)]
            .into_iter()
            .chain(recording)
            .collect()
    }

    fn status_left(&self, tab: Option<&EditorTabState>) -> Vec<Segment> {
        let theme = &self.theme.core;
        let mut segments = Vec::new();
        let mut push = |text: String, color, rank| segments.push(Segment { text, color, rank });

        match tab {
            Some(tab) => {
                let language = tab.path.as_deref().and_then(LanguageId::from_path);
                let name = language.map_or("Text", LanguageId::display_name);
                push(name.to_string(), theme.palette_fg, 4);
                match &tab.disk_state {
                    DiskState::ConflictExternalModified => {
                        push("[CONFLICT]".to_string(), theme.error_fg, 0)
                    }
                    DiskState::MissingOnDisk => push("[DELETED]".to_string(), theme.error_fg, 0),
                    DiskState::ReloadedFromDisk { .. } => {
                        push("[RELOADED]".to_string(), theme.palette_muted_fg, 5)
                    }
                    DiskState::InSync => {}
                }
            }
            // 前面已经写着是哪次提交了，拷贝放在哪里不用管。
            None if self.store.state().viewing.is_some() => {}
            None => {
                let root = self.store.state().workspace_root.display().to_string();
                push(root, theme.palette_muted_fg, 7);
            }
        }

        if let Some((text, color)) = self.lsp_status_text(tab) {
            push(text, color, 3);
        }

        let problems = self.store.state().problems.items();
        for (severity, rank) in [(ProblemSeverity::Error, 1), (ProblemSeverity::Warning, 2)] {
            let count = problems.iter().filter(|p| p.severity == severity).count();
            if count > 0 {
                let text = format!("{} {count}", severity_icon(severity));
                push(text, severity_color(theme, severity), rank);
            }
        }
        segments
    }

    fn status_right(&self, tab: Option<&EditorTabState>) -> Vec<Segment> {
        let theme = &self.theme.core;
        let muted = theme.palette_muted_fg;
        let mut segments = Vec::new();
        let mut push = |text: String, color, rank| segments.push(Segment { text, color, rank });

        let pressed = self.vim.keys.pressed();
        if !pressed.is_empty() {
            push(pressed, theme.palette_fg, 0);
        }
        if let Some(tab) = tab {
            push(indent_label(tab.indent_unit()), muted, 5);
            let (row, col) = tab.buffer.cursor();
            push(format!("{}:{}", row + 1, col + 1), theme.palette_fg, 0);
        }
        if let Some(key) = self.key_label_for(&Command::OpenCommandLine) {
            push(format!("{key} Commands"), muted, 6);
        }
        segments
    }

    /// 当前文件的语言服务器状态；没有打开文件时显示仍在忙的那个。
    fn lsp_status_text(&self, tab: Option<&EditorTabState>) -> Option<(String, Color)> {
        let state = self.store.state();
        let theme = &self.theme.core;
        let (key, status) = match tab.and_then(|tab| tab.path.as_deref()) {
            // 每帧都要用，所以不去磁盘上找项目根目录，只在已知的服务器里挑：
            // 根目录包含这个文件、且层级最深的那个。工作区外的文件归工作区根目录。
            Some(path) => {
                let server = LanguageId::from_path(path)?.server_kind()?;
                let root = &state.workspace_root;
                let lookup = if path.starts_with(root) { path } else { root };
                state
                    .lsp
                    .server_status
                    .iter()
                    .filter(|(key, _)| key.server == server && lookup.starts_with(&key.root))
                    .max_by_key(|(key, _)| key.root.components().count())?
            }
            None => state
                .lsp
                .server_status
                .iter()
                .find(|(_, status)| status.current_task().is_some())?,
        };
        let name = key.server.name();
        Some(match status.phase {
            LspServerPhase::NotFound => (format!("{name} not found"), theme.warning_fg),
            LspServerPhase::Stopped => (format!("{name} stopped"), theme.error_fg),
            LspServerPhase::Starting => (format!("{name} starting…"), theme.palette_muted_fg),
            LspServerPhase::Ready => match task_text(status) {
                Some(task) => (format!("{name} {task}"), theme.header_fg),
                None => (name.to_string(), theme.palette_muted_fg),
            },
        })
    }
}

const SEGMENT_GAP: usize = 2;

fn segments_width(segments: &[Segment]) -> usize {
    segments
        .iter()
        .map(|segment| segment.text.width() + SEGMENT_GAP)
        .sum()
}

fn task_text(status: &LspServerStatus) -> Option<String> {
    let task = status.current_task()?;
    let mut text = task.title.clone();
    if let Some(percentage) = task.percentage {
        text = format!("{text} {percentage}%");
    } else if let Some(message) = task.message.as_deref().filter(|m| !m.is_empty()) {
        text = format!("{text} {message}");
    }
    shorten(&mut text, MAX_TASK_WIDTH);
    Some(text)
}

/// 比 `width` 宽就截短，末尾加上省略号。
fn shorten(text: &mut String, width: usize) {
    if text.width() <= width {
        return;
    }
    text.truncate(truncate_to_width(text, width.saturating_sub(1)));
    if width > 0 {
        text.push('…');
    }
}

/// 按 Tab 键插入什么。
fn indent_label(indent: IndentUnit) -> String {
    match indent {
        IndentUnit::Tabs(1) => "Tab".to_string(),
        IndentUnit::Tabs(count) => format!("Tab×{count}"),
        IndentUnit::Spaces(count) => format!("Spaces: {count}"),
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/status.rs"]
mod tests;
