//! Markdown 里画成图片的公式：在后台画，画好的留着。

use super::Background;
use crate::core::color::Rgb;
use crate::core::wakeup::WakeupSender;
use crate::kernel::editor::TabId;
use crate::ui::core::image::Image;
use crate::views::math::{FormulaSource, FormulaView, Formulas, PlacedFormula};
use rustc_hash::FxHashMap;
use std::rc::Rc;
use tokio::runtime::Handle;

/// 最多留这么多张图，再多就丢掉最久没显示过的一半。
const MAX_IMAGES: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ImageKey {
    formula: FormulaSource,
    cols: u16,
    cell: (u16, u16),
    color: Rgb,
}

struct Slot {
    /// `None` 表示还在画。
    image: Option<Image>,
    last_shown: u64,
}

/// 光标所在的公式上一次画好的样子。
struct Preview {
    tab: TabId,
    /// 公式从第几行开始。
    row: usize,
    view: FormulaView,
}

pub(in crate::app::workbench) struct FormulaState {
    /// 排版时用来决定每个公式怎么显示。
    pub(in crate::app::workbench) shared: Rc<Formulas>,
    images: FxHashMap<ImageKey, Slot>,
    clock: u64,
    background: Background<(ImageKey, Option<Image>)>,
    preview: Option<Preview>,
    /// 有公式从图片改成了字符，宽度和以前不同。
    has_new_sizes: bool,
}

impl FormulaState {
    pub(in crate::app::workbench) fn new(executor: Handle, wakeup: Option<WakeupSender>) -> Self {
        Self {
            shared: Rc::default(),
            images: FxHashMap::default(),
            clock: 0,
            background: Background::new(executor, wakeup),
            preview: None,
            has_new_sizes: false,
        }
    }

    /// 每一帧画正文之前调用。返回公式的大小是否可能变了。
    pub(in crate::app::workbench) fn begin_frame(&mut self, cell: Option<(u16, u16)>) -> bool {
        let has_new_cell = self.shared.begin_frame(cell);
        self.clock += 1;
        if self.images.len() > MAX_IMAGES {
            let mut shown: Vec<u64> = self.images.values().map(|slot| slot.last_shown).collect();
            shown.sort_unstable();
            let oldest_kept = shown[shown.len() / 2];
            self.images
                .retain(|_, slot| slot.last_shown >= oldest_kept || slot.image.is_none());
        }
        std::mem::take(&mut self.has_new_sizes) || has_new_cell
    }

    /// 公式的图片；还没画好时返回 `None`。
    pub(in crate::app::workbench) fn image(
        &mut self,
        formula: &PlacedFormula,
        color: Rgb,
    ) -> Option<&Image> {
        let cell = self.shared.cell()?;
        let key = ImageKey {
            formula: formula.formula.source.clone(),
            cols: formula.place.cols,
            cell,
            color,
        };
        let slot = self.images.entry(key).or_insert_with_key(|key| {
            let (key, formula) = (key.clone(), formula.clone());
            self.background.spawn(move || {
                let image = formula.draw(cell, color);
                (key, image)
            });
            Slot {
                image: None,
                last_shown: 0,
            }
        });
        slot.last_shown = self.clock;
        slot.image.as_ref()
    }

    /// 正在改的公式显示什么。新的还没画好，或者改到一半不成立时，留着上一次的，免得闪。
    pub(in crate::app::workbench) fn preview(
        &mut self,
        (tab, row): (TabId, usize),
        view: FormulaView,
        color: Rgb,
    ) -> FormulaView {
        let is_ready = match &view {
            FormulaView::Pixels(formula) => self.image(formula, color).is_some(),
            FormulaView::Text(_) | FormulaView::Source => true,
            FormulaView::Invalid(_) => false,
        };
        let last = self.preview.as_ref();
        let last = last.filter(|last| (last.tab, last.row) == (tab, row));
        match last {
            Some(last) if !is_ready => last.view.clone(),
            _ if !is_ready => view,
            _ => {
                let shown = view.clone();
                self.preview = Some(Preview { tab, row, view });
                shown
            }
        }
    }

    /// 收下画好的图片。返回要不要重画。
    pub(in crate::app::workbench) fn poll(&mut self) -> bool {
        let mut changed = false;
        for (key, image) in self.background.finished() {
            changed = true;
            match image {
                Some(image) => {
                    if let Some(slot) = self.images.get_mut(&key) {
                        slot.image = Some(image);
                    }
                }
                None => {
                    self.shared.use_text(&key.formula);
                    self.has_new_sizes = true;
                    self.images.remove(&key);
                }
            }
        }
        changed
    }
}
