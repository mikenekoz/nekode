//! LaTeX 公式：终端能显示图片就画成像素，否则排成字符。
//! - pixels: 用 RaTeX 画成图片
//! - text: 用字符拼

mod pixels;
mod text;

pub use pixels::Placement;

use crate::core::isolate::isolate;
use ratex_layout::{layout, to_display_list, LayoutOptions};
use ratex_parser::parse_node::ParseNode;
use ratex_types::display_item::DisplayList;
use ratex_types::math_style::MathStyle;
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock};

/// 记住这么多个公式，再多就从头来过。
const MAX_KNOWN: usize = if cfg!(test) { 20 } else { 4000 };
/// 长过这么多字节的不排版，免得卡住界面。
const MAX_LEN: usize = 8 * 1024;

/// 一个公式的写法。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FormulaSource {
    pub latex: String,
    /// 自己占几行的 `$$…$$`；否则是夹在文字里、只能占一行的 `$…$`。
    pub is_display: bool,
}

/// 看懂了的公式。
#[derive(Debug)]
pub struct Formula {
    pub source: FormulaSource,
    nodes: Vec<ParseNode>,
    size: pixels::Size,
    /// 排成字符的样子，用到时才排；有不会排的内容时是 `None`。
    text: OnceLock<Option<Vec<String>>>,
}

/// 一个公式现在该怎么显示。
#[derive(Debug, Clone)]
pub enum FormulaView {
    Pixels(PlacedFormula),
    /// 一行或几行字符，一样宽。
    Text(Vec<String>),
    /// 写错了，以及错在哪里。
    Invalid(String),
    /// 排不出来，显示原文。
    Source,
}

/// 要画成图片的公式，以及画多大。
#[derive(Debug, Clone)]
pub struct PlacedFormula {
    pub formula: Arc<Formula>,
    pub place: Placement,
}

/// 看过的公式都记在这里，几篇文档共用。
#[derive(Debug, Default)]
pub struct Formulas {
    /// 一格的宽和高是多少像素；终端不能显示图片时没有。
    cell: Cell<Option<(u16, u16)>>,
    known: RefCell<FxHashMap<FormulaSource, Known>>,
    /// 画到第几帧了。
    frame: Cell<u64>,
}

#[derive(Debug, Clone)]
struct Known {
    formula: Result<Arc<Formula>, String>,
    can_draw: bool,
    /// 最近在第几帧用过。
    last_used: u64,
}

impl FormulaView {
    /// 占屏幕上的几行；显示原文的不另外占地方。
    pub fn rows(&self) -> usize {
        match self {
            Self::Pixels(placed) => placed.place.rows.into(),
            Self::Text(rows) => rows.len(),
            Self::Invalid(_) | Self::Source => 0,
        }
    }
}

impl Formula {
    fn new(source: FormulaSource) -> Result<Self, String> {
        if source.latex.len() > MAX_LEN {
            return Err("too long".to_string());
        }
        let parsed = isolate(|| {
            let nodes = ratex_parser::parse(&source.latex).map_err(|error| error.message)?;
            let list = lay_out(&nodes, source.is_display, LayoutOptions::default());
            Ok((nodes, pixels::Size::of(&list)))
        });
        let (nodes, size) = parsed.unwrap_or_else(|| Err("cannot be shown".to_string()))?;
        Ok(Self {
            source,
            nodes,
            size,
            text: OnceLock::new(),
        })
    }

    fn text(&self) -> Option<&[String]> {
        let text = self.text.get_or_init(|| {
            isolate(|| match self.source.is_display {
                true => text::block(&self.nodes),
                false => text::inline(&self.nodes).map(|line| vec![line]),
            })
            .flatten()
        });
        text.as_deref()
    }
}

fn lay_out(nodes: &[ParseNode], is_display: bool, options: LayoutOptions) -> DisplayList {
    let style = match is_display {
        true => MathStyle::Display,
        false => MathStyle::Text,
    };
    to_display_list(&layout(nodes, &LayoutOptions { style, ..options }))
}

impl Formulas {
    /// 每一帧画之前告诉它一格多少像素。返回和以前是否不同。
    pub fn begin_frame(&self, cell: Option<(u16, u16)>) -> bool {
        let last = self.frame.get();
        self.frame.set(last + 1);
        // 只丢上一帧没用到的：一篇文档里的公式再多，也不会每一帧都重新排版。
        let mut known = self.known.borrow_mut();
        if known.len() > MAX_KNOWN {
            known.retain(|_, formula| formula.last_used >= last);
        }
        self.cell.replace(cell) != cell
    }

    pub fn cell(&self) -> Option<(u16, u16)> {
        self.cell.get()
    }

    /// 这个公式画不成图片（比如没有字体能画其中的字），以后都用字符。
    pub fn use_text(&self, source: &FormulaSource) {
        if let Some(known) = self.known.borrow_mut().get_mut(source) {
            known.can_draw = false;
        }
    }

    fn known(&self, latex: &str, is_display: bool) -> Known {
        let source = FormulaSource {
            latex: latex.to_string(),
            is_display,
        };
        let mut known = self.known.borrow_mut();
        let new = |source: &FormulaSource| Known {
            formula: Formula::new(source.clone()).map(Arc::new),
            can_draw: true,
            last_used: 0,
        };
        let known = known.entry(source).or_insert_with_key(new);
        known.last_used = self.frame.get();
        known.clone()
    }

    /// 自己占几行的公式，最多 `max_cols` 列宽。
    pub fn display(&self, latex: &str, max_cols: u16) -> FormulaView {
        self.view(self.known(latex, true), max_cols)
    }

    /// 夹在文字里的公式，占一行。
    pub fn inline(&self, latex: &str) -> FormulaView {
        self.view(self.known(latex, false), u16::MAX)
    }

    fn view(&self, known: Known, max_cols: u16) -> FormulaView {
        let formula = match known.formula {
            Ok(formula) => formula,
            Err(error) => return FormulaView::Invalid(error),
        };
        let cell = self.cell.get().filter(|_| known.can_draw);
        let place = cell.and_then(|cell| match formula.source.is_display {
            true => formula.size.display(cell, max_cols),
            false => formula.size.inline(cell),
        });
        if let Some(place) = place {
            return FormulaView::Pixels(PlacedFormula { formula, place });
        }
        let text = formula.text().filter(|rows| {
            let width = rows.first().map_or(0, |row| text::width(row));
            (1..=usize::from(max_cols)).contains(&width)
        });
        text.map_or(FormulaView::Source, |text| FormulaView::Text(text.to_vec()))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/views/math.rs"]
mod tests;
