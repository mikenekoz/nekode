use super::super::Workbench;
use crate::core::text_window::truncate_to_width;
use crate::core::Command;
use crate::kernel::editor::{DiskState, EditorTabState};
use crate::kernel::language::{IndentUnit, LanguageId};
use crate::kernel::lsp_status::{LspServerPhase, LspServerStatus};
use crate::kernel::ProblemSeverity;
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Color, Mod, Style as UiStyle};
use unicode_width::UnicodeWidthStr;

/// 右侧的一段信息。放不下时按 `rank` 从大到小依次舍弃。
struct Segment {
    text: String,
    color: Color,
    rank: u8,
}

/// 任务说明可能很长（文件路径、crate 名），超过就截断，别把其他信息挤掉。
const MAX_TASK_WIDTH: usize = 36;

/// 判断文件用什么缩进时最多看多少行。
const INDENT_SAMPLE_LINES: usize = 200;

impl Workbench {
    /// 状态栏：左侧当前文件与问题数，右侧语言服务器、语言、缩进、光标位置。
    /// 命令行激活时整条状态栏由 `:` 命令行覆盖（见 layout）。
    pub(super) fn paint_status(&self, painter: &mut Painter, area: UiRect) {
        if area.is_empty() {
            return;
        }
        let theme = &self.theme.core;
        let base = UiStyle::default().bg(theme.statusbar_bg);
        painter.fill_rect(area, base.fg(theme.palette_fg));

        let tab = self.active_editor_tab();
        let mut segments = self.status_segments(tab);
        let mut width = segments_width(&segments);
        // 先保证右侧信息不超过一半宽度，剩下的留给文件名。
        while width > area.w as usize / 2 {
            let Some(least) = (0..segments.len()).max_by_key(|&i| segments[i].rank) else {
                break;
            };
            segments.remove(least);
            width = segments_width(&segments);
        }

        let left_w = (area.w as usize).saturating_sub(width);
        let left = UiRect::new(area.x, area.y, left_w as u16, 1);
        self.paint_status_left(painter, left, tab, base);

        let mut x = left.right();
        for segment in segments {
            painter.text_clipped(
                Pos::new(x, area.y),
                segment.text.as_str(),
                base.fg(segment.color),
                area,
            );
            x = x.saturating_add((segment.text.width() + SEGMENT_GAP) as u16);
        }
    }

    fn paint_status_left(
        &self,
        painter: &mut Painter,
        area: UiRect,
        tab: Option<&EditorTabState>,
        base: UiStyle,
    ) {
        let theme = &self.theme.core;
        let Some(tab) = tab else {
            let root = self.store.state().workspace_root.display().to_string();
            painter.text_clipped(
                Pos::new(area.x.saturating_add(1), area.y),
                root,
                base.fg(theme.palette_muted_fg),
                area,
            );
            return;
        };

        let mut x = area.x.saturating_add(1);
        let name = match tab.path.as_deref() {
            Some(path) => path
                .strip_prefix(&self.store.state().workspace_root)
                .unwrap_or(path)
                .display()
                .to_string(),
            None => tab.title.clone(),
        };
        painter.text_clipped(
            Pos::new(x, area.y),
            name.as_str(),
            base.fg(theme.palette_fg).add_mod(Mod::BOLD),
            area,
        );
        x = x.saturating_add(name.width() as u16 + 1);

        if tab.dirty {
            painter.text_clipped(Pos::new(x, area.y), "●", base.fg(theme.warning_fg), area);
            x = x.saturating_add(2);
        }
        let (disk, color) = match &tab.disk_state {
            DiskState::ConflictExternalModified => ("[CONFLICT]", theme.error_fg),
            DiskState::MissingOnDisk => ("[DELETED]", theme.error_fg),
            DiskState::ReloadedFromDisk { .. } => ("[RELOADED]", theme.palette_muted_fg),
            DiskState::InSync => return,
        };
        painter.text_clipped(Pos::new(x, area.y), disk, base.fg(color), area);
    }

    fn status_segments(&self, tab: Option<&EditorTabState>) -> Vec<Segment> {
        let theme = &self.theme.core;
        let muted = theme.palette_muted_fg;
        let mut segments = Vec::new();
        let mut push = |text: String, color, rank| segments.push(Segment { text, color, rank });

        if let Some((text, color)) = self.lsp_status_text(tab) {
            push(text, color, 3);
        }

        let (errors, warnings) = self.problem_counts();
        if errors > 0 {
            push(format!("✕ {errors}"), theme.error_fg, 1);
        }
        if warnings > 0 {
            push(format!("▲ {warnings}"), theme.warning_fg, 2);
        }

        if let Some(tab) = tab {
            let (indent, mixed) = indent_label(tab);
            push(indent, if mixed { theme.warning_fg } else { muted }, 5);
            let language = tab.path.as_deref().and_then(LanguageId::from_path);
            push(
                language
                    .map_or("Text", LanguageId::display_name)
                    .to_string(),
                theme.palette_fg,
                4,
            );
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

    fn problem_counts(&self) -> (usize, usize) {
        let mut counts = (0, 0);
        for item in self.store.state().problems.items() {
            match item.severity {
                ProblemSeverity::Error => counts.0 += 1,
                ProblemSeverity::Warning => counts.1 += 1,
                _ => {}
            }
        }
        counts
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
    if text.width() > MAX_TASK_WIDTH {
        text.truncate(truncate_to_width(&text, MAX_TASK_WIDTH - 1));
        text.push('…');
    }
    Some(text)
}

/// Tab 键插入什么；文件现有内容用空格缩进时一并指出，因为继续编辑会混用。
fn indent_label(tab: &EditorTabState) -> (String, bool) {
    let unit = match tab.path.as_deref().and_then(LanguageId::from_path) {
        Some(language) => language.indent_unit(),
        None => IndentUnit::OneTab,
    };
    let unit = match unit {
        IndentUnit::OneTab => "Tab",
        IndentUnit::TwoTabs => "Tab×2",
    };
    if is_space_indented(tab) {
        (format!("{unit} (file: spaces)"), true)
    } else {
        (unit.to_string(), false)
    }
}

/// 前若干行里，以两个以上空格开头的行多于以 Tab 开头的行。
fn is_space_indented(tab: &EditorTabState) -> bool {
    let (mut tabs, mut spaces) = (0usize, 0usize);
    for line in tab.buffer.rope().lines().take(INDENT_SAMPLE_LINES) {
        let mut chars = line.chars();
        match (chars.next(), chars.next()) {
            (Some('\t'), _) => tabs += 1,
            (Some(' '), Some(' ')) => spaces += 1,
            _ => {}
        }
    }
    spaces > tabs
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/status.rs"]
mod tests;
