//! 标签栏：每个标签画在哪，指针下面是哪个。放不下时左右滚动，两端显示还有几个。

use crate::core::text_window::truncate_to_width;
use crate::kernel::editor::{EditorPaneState, EditorTabState, TabId};
use crate::kernel::ProblemSeverity;
use crate::ui::core::geom::{Pos, Rect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style};
use crate::ui::core::theme::Theme;
use std::path::Path;
use unicode_width::UnicodeWidthStr;

/// 标签里除文字外的宽度：左边一格，右边是空格、标记和空格。
const PADDING: usize = 4;
/// 点标记和它右边的空格都算点中关闭按钮。
const CLOSE_WIDTH: u16 = 2;
const MAX_LABEL_WIDTH: usize = 40;
/// 两端「还有几个」的宽度。
const MORE_WIDTH: usize = 4;
/// 活动标签左缘的强调竖条。
const ACTIVE_TAB_BAR: char = '\u{258E}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabRowHit {
    Title(usize),
    Close(usize),
    /// 点在两端的「还有几个」上，往那边翻。
    Earlier,
    Later,
}

#[derive(Debug)]
pub struct TabSlot {
    pub index: usize,
    pub area: Rect,
    title: String,
    /// 同名文件靠它区分；没有同名的就是空的。
    folder: String,
}

impl TabSlot {
    /// 去掉关闭按钮的部分，点它切换到这个标签。
    pub fn title_area(&self) -> Rect {
        let w = self.area.w.saturating_sub(CLOSE_WIDTH);
        Rect::new(self.area.x, self.area.y, w, self.area.h)
    }
}

#[derive(Debug, Default)]
pub struct TabRow {
    area: Rect,
    slots: Vec<TabSlot>,
    count: usize,
    /// 从第几个标签开始显示。
    first: usize,
    /// 上次为了让它露出来而滚动过的活动标签；之后可以随意滚开。
    revealed: Option<TabId>,
}

impl TabRow {
    /// 按当前的标签重新排。活动标签换了就滚到它露出来为止。
    pub fn layout(&mut self, area: Rect, pane: &EditorPaneState) {
        let tabs = &pane.tabs;
        self.area = Rect::new(area.x, area.y, area.w, area.h.min(1));
        self.slots.clear();
        self.count = tabs.len();
        if self.area.is_empty() || tabs.is_empty() {
            return;
        }

        let room = area.w as usize;
        let max_label = MAX_LABEL_WIDTH.min(room.saturating_sub(PADDING + 2 * MORE_WIDTH));
        let labels: Vec<_> = (0..tabs.len()).map(|i| label(tabs, i, max_label)).collect();
        let width = |(title, folder): &(String, String)| match folder.width() {
            0 => title.width() + PADDING,
            folder => title.width() + 1 + folder + PADDING,
        };
        let widths: Vec<usize> = labels.iter().map(width).collect();
        let used = |first: usize, end: usize| {
            let more = usize::from(first > 0) + usize::from(end < tabs.len());
            more * MORE_WIDTH + widths[first..end].iter().sum::<usize>()
        };
        let end_from = |first: usize| {
            let fits = |&end: &usize| used(first, end) <= room;
            (first + 1..=tabs.len())
                .rev()
                .find(fits)
                .unwrap_or(first + 1)
        };

        self.first = self.first.min(tabs.len() - 1);
        let active = pane.active.min(tabs.len() - 1);
        if self.revealed != Some(tabs[active].id) {
            self.revealed = Some(tabs[active].id);
            self.first = self.first.min(active);
            while end_from(self.first) <= active {
                self.first += 1;
            }
        }
        // 右边有空位就往回拉，不留白。
        while self.first > 0 && used(self.first - 1, tabs.len()) <= room {
            self.first -= 1;
        }

        let end = end_from(self.first);
        // 窄到只剩几格时让给标签本身。
        let has_earlier = self.first > 0 && room > 2 * MORE_WIDTH;
        let mut x = area.x + if has_earlier { MORE_WIDTH as u16 } else { 0 };
        for (index, (title, folder)) in labels.into_iter().enumerate() {
            if !(self.first..end).contains(&index) {
                continue;
            }
            let slot = Rect::new(x, area.y, widths[index] as u16, 1);
            x += slot.w;
            self.slots.push(TabSlot {
                index,
                area: slot.intersect(self.area),
                title,
                folder,
            });
        }
    }

    pub fn slots(&self) -> &[TabSlot] {
        &self.slots
    }

    /// 往左或往右滚几个标签。
    pub fn scroll_by(&mut self, delta: isize) {
        let hidden_later = self.hidden_later();
        if delta < 0 || hidden_later > 0 {
            let delta = delta.min(hidden_later as isize);
            self.first = self.first.saturating_add_signed(delta);
        }
    }

    /// 往左或往右翻一屏。
    pub fn page(&mut self, forward: bool) {
        let page = self.slots.len().max(1) as isize;
        self.scroll_by(if forward { page } else { -page });
    }

    fn hidden_later(&self) -> usize {
        self.count - self.slots.last().map_or(self.count, |slot| slot.index + 1)
    }

    pub fn hit(&self, at: Pos) -> Option<TabRowHit> {
        if !self.area.contains(at) {
            return None;
        }
        if let Some(slot) = self.slot_at(at) {
            return Some(match slot.title_area().contains(at) {
                true => TabRowHit::Title(slot.index),
                false => TabRowHit::Close(slot.index),
            });
        }
        let first = self.slots.first()?;
        if at.x < first.area.x {
            Some(TabRowHit::Earlier)
        } else if self.hidden_later() > 0 {
            Some(TabRowHit::Later)
        } else {
            None
        }
    }

    /// 指针在哪个标签上，包括它的关闭按钮。
    pub fn tab_at(&self, at: Pos) -> Option<usize> {
        self.slot_at(at).map(|slot| slot.index)
    }

    fn slot_at(&self, at: Pos) -> Option<&TabSlot> {
        self.slots.iter().find(|slot| slot.area.contains(at))
    }

    /// 在这里放下标签时插到第几个之前，以及插入标记画在哪一列。
    pub fn insertion(&self, at: Pos) -> Option<(usize, u16)> {
        if !self.area.contains(at) {
            return None;
        }
        let before = |slot: &&TabSlot| at.x < slot.area.x + slot.area.w / 2;
        if let Some(slot) = self.slots.iter().find(before) {
            return Some((slot.index, slot.area.x));
        }
        let last = self.slots.last()?;
        let x = last.area.right().min(self.area.right() - 1);
        Some((last.index + 1, x))
    }

    pub fn paint(
        &self,
        painter: &mut Painter,
        pane: &EditorPaneState,
        theme: &Theme,
        hovered: Option<usize>,
    ) {
        if self.slots.is_empty() {
            painter.fill_rect(self.area, Style::default().bg(theme.editor_bg));
            return;
        }
        let base = Style::default().bg(theme.tab_bar_bg).fg(theme.palette_fg);
        painter.fill_rect(self.area, base);
        for slot in &self.slots {
            let Some(tab) = pane.tabs.get(slot.index) else {
                continue;
            };
            let active = slot.index == pane.active;
            paint_tab(
                painter,
                slot,
                tab,
                theme,
                active,
                hovered == Some(slot.index),
            );
        }

        let muted = Style::default().fg(theme.palette_muted_fg);
        let start = Pos::new(self.area.x, self.area.y);
        if self.slots[0].area.x > start.x {
            painter.text_clipped(start, format!("‹{}", self.first), muted, self.area);
        }
        let later = self.hidden_later();
        if later > 0 {
            let text = format!("{later}›");
            let x = self.area.right().saturating_sub(text.width() as u16);
            painter.text_clipped(Pos::new(x, self.area.y), text, muted, self.area);
        }
    }
}

fn paint_tab(
    painter: &mut Painter,
    slot: &TabSlot,
    tab: &EditorTabState,
    theme: &Theme,
    active: bool,
    hovered: bool,
) {
    let muted = Style::default().fg(theme.palette_muted_fg);
    let (mut title, mut folder) = (muted, muted);
    if active {
        // 有分层底色时，活动标签与编辑区同色、像从标签栏里“接”下来；没有时用选中色标出。
        let (bg, fg) = if theme.is_layered() {
            (theme.editor_bg, theme.palette_fg)
        } else {
            (theme.palette_selected_bg, theme.palette_selected_fg)
        };
        let style = Style::default().bg(bg).fg(fg);
        painter.fill_rect(slot.area, style);
        let start = Pos::new(slot.area.x, slot.area.y);
        painter.vline(start, 1, ACTIVE_TAB_BAR, style.fg(theme.focus_border));
        title = style.add_mod(Mod::BOLD);
        folder = if theme.is_layered() { muted } else { style };
    }
    let mut problems = tab.diagnostics().items().iter();
    if problems.any(|problem| problem.severity == ProblemSeverity::Error) {
        title = title.fg(theme.error_fg);
    }

    let at = |x| Pos::new(x, slot.area.y);
    let x = slot.area.x + 1;
    painter.text_clipped(at(x), slot.title.as_str(), title, slot.area);
    let x = x + slot.title.width() as u16 + 1;
    painter.text_clipped(at(x), slot.folder.as_str(), folder, slot.area);

    let mark = if hovered {
        Some(("×", theme.accent_fg))
    } else if tab.dirty {
        Some(("●", theme.warning_fg))
    } else {
        active.then_some(("×", theme.palette_muted_fg))
    };
    if let Some((mark, color)) = mark {
        let x = slot.area.right().saturating_sub(CLOSE_WIDTH);
        painter.text_clipped(at(x), mark, folder.fg(color), slot.area);
    }
}

/// 标签上的文件名和用来区分同名文件的目录，合起来不超过 `max_width`。
fn label(tabs: &[EditorTabState], index: usize, max_width: usize) -> (String, String) {
    let title = ellipsize(&tabs[index].title, max_width);
    let room = max_width.saturating_sub(title.width() + 1);
    let folder = distinguishing_folder(tabs, index).unwrap_or_default();
    (title, ellipsize(&folder, room))
}

/// 所在目录里能和其他同名文件区分开的最短一段。
fn distinguishing_folder(tabs: &[EditorTabState], index: usize) -> Option<String> {
    let tab = &tabs[index];
    let path = tab.path.as_deref()?;
    let twins = tabs.iter().filter(|other| other.title == tab.title);
    let twins = twins.filter_map(|other| other.path.as_deref());
    let twins: Vec<&Path> = twins.filter(|other| *other != path).collect();
    if twins.is_empty() {
        return None;
    }
    let depth = path.parent()?.components().count();
    let is_unique = |n: &usize| {
        let own = parent_tail(path, *n);
        twins.iter().all(|twin| parent_tail(twin, *n) != own)
    };
    let shortest = (1..depth).find(is_unique).unwrap_or(depth);
    Some(parent_tail(path, shortest).join("/"))
}

/// 所在目录的最后 `n` 段。
fn parent_tail(path: &Path, n: usize) -> Vec<String> {
    let folders = path.parent().into_iter().flat_map(Path::components).rev();
    let name = |folder: std::path::Component| folder.as_os_str().to_string_lossy().into_owned();
    let mut tail: Vec<String> = folders.take(n).map(name).collect();
    tail.reverse();
    tail
}

fn ellipsize(text: &str, max_width: usize) -> String {
    if text.width() <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    let keep = truncate_to_width(text, max_width - 1);
    format!("{}…", &text[..keep])
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/tab_row.rs"]
mod tests;
