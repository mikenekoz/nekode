use super::super::Workbench;
use super::outline::item_icon;
use crate::kernel::editor::outline_ancestors_at;
use crate::ui::core::geom::{Pos, Rect as UiRect};
use crate::ui::core::painter::Painter;
use crate::ui::core::style::{Mod, Style as UiStyle};
use unicode_width::UnicodeWidthStr;

const SEPARATOR: &str = " › ";

struct Crumb {
    icon: &'static str,
    text: String,
    icon_style: UiStyle,
    style: UiStyle,
    /// 对应的大纲项；路径部分没有。
    item: Option<usize>,
}

impl Crumb {
    fn width(&self) -> usize {
        let icon = self.icon.width();
        self.text.width() + if icon > 0 { icon + 1 } else { 0 }
    }
}

impl Workbench {
    /// 标签栏下的一行：文件路径，以及光标所在的类型和函数。
    pub(super) fn paint_breadcrumbs(&mut self, painter: &mut Painter, area: UiRect) {
        let mut crumbs = self.breadcrumbs();
        let hidden = drop_leading(&mut crumbs, area.w.saturating_sub(1) as usize);

        let theme = &self.theme.core;
        let muted = UiStyle::default().fg(theme.palette_muted_fg);
        let mut x = area.x + 1;
        let mut paint = |x: &mut u16, text: &str, style| {
            painter.text_clipped(Pos::new(*x, area.y), text, style, area);
            *x = x.saturating_add(text.width() as u16);
        };
        if hidden {
            paint(&mut x, "…", muted);
            paint(&mut x, SEPARATOR, muted);
        }
        for (index, crumb) in crumbs.iter().enumerate() {
            if index > 0 {
                paint(&mut x, SEPARATOR, muted);
            }
            if let Some(item) = crumb.item {
                let hit = UiRect::new(x, area.y, crumb.width() as u16, 1).intersect(area);
                self.frame_layout.breadcrumbs.push((hit, item));
            }
            if !crumb.icon.is_empty() {
                paint(&mut x, crumb.icon, crumb.icon_style);
                x = x.saturating_add(1);
            }
            paint(&mut x, &crumb.text, crumb.style);
        }
    }

    fn breadcrumbs(&self) -> Vec<Crumb> {
        let Some(tab) = self.active_editor_tab() else {
            return Vec::new();
        };
        let theme = &self.theme.core;
        let muted = UiStyle::default().fg(theme.palette_muted_fg);
        let plain = UiStyle::default().fg(theme.palette_fg);
        let path = match tab.path.as_deref() {
            Some(path) => self.store.state().relative_label(path),
            None => tab.title.clone(),
        };
        let mut crumbs: Vec<Crumb> = path
            .split(std::path::MAIN_SEPARATOR)
            .filter(|part| !part.is_empty())
            .map(|part| Crumb {
                icon: "",
                text: part.to_string(),
                icon_style: muted,
                style: muted,
                item: None,
            })
            .collect();
        if let Some(file) = crumbs.last_mut() {
            file.style = plain.add_mod(Mod::BOLD);
        }

        let items = self.outline.items();
        for index in outline_ancestors_at(items, tab.buffer.cursor().0) {
            let (icon, color) = item_icon(items[index].kind, theme);
            crumbs.push(Crumb {
                icon,
                text: items[index].name.clone(),
                icon_style: UiStyle::default().fg(color),
                style: plain,
                item: Some(index),
            });
        }
        crumbs
    }
}

/// 太长时从最外层的目录开始省略，保住最靠内的几级。返回是否省略过。
fn drop_leading(crumbs: &mut Vec<Crumb>, width: usize) -> bool {
    let total = |crumbs: &[Crumb], hidden: bool| {
        let gaps = crumbs.len().saturating_sub(1) * SEPARATOR.width();
        let mark = if hidden { 1 + SEPARATOR.width() } else { 0 };
        crumbs.iter().map(Crumb::width).sum::<usize>() + gaps + mark
    };
    let mut hidden = false;
    while crumbs.len() > 1 && total(crumbs, hidden) > width {
        crumbs.remove(0);
        hidden = true;
    }
    hidden
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/render/breadcrumbs.rs"]
mod tests;
