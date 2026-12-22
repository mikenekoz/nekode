//! 用字符拼出公式。和画图片共用 RaTeX 的语法树，两边认识的命令和报的错都一样。
//! 遇到不会排的内容返回 `None`。

use ratex_font::symbols::{get_symbol, Mode as SymbolMode};
use ratex_parser::parse_node::{AtomFamily, Mode, ParseNode};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// 一块字符，每行一样宽。
#[derive(Debug, Clone, Default)]
struct Block {
    rows: Vec<String>,
    width: usize,
    /// 左右拼接时对齐哪一行。
    base: usize,
}

impl Block {
    fn new(rows: Vec<String>, base: usize) -> Self {
        let width = rows.iter().map(|row| row.width()).max().unwrap_or(0);
        let pad = |row: String| {
            let missing = width - row.width();
            row + &" ".repeat(missing)
        };
        Self {
            rows: rows.into_iter().map(pad).collect(),
            width,
            base,
        }
    }

    fn line(text: impl Into<String>) -> Self {
        Self::new(vec![text.into()], 0)
    }

    fn height(&self) -> usize {
        self.rows.len()
    }

    fn below(&self) -> usize {
        self.height() - self.base
    }

    fn centered(&self, width: usize) -> Vec<String> {
        self.aligned(width, 'c')
    }

    fn aligned(&self, width: usize, align: char) -> Vec<String> {
        let extra = width.saturating_sub(self.width);
        let left = match align {
            'l' => 0,
            'r' => extra,
            _ => extra / 2,
        };
        let pad = |row: &String| format!("{}{row}{}", " ".repeat(left), " ".repeat(extra - left));
        self.rows.iter().map(pad).collect()
    }

    /// 左右拼接，对齐基线。
    fn join(parts: Vec<Self>) -> Self {
        let parts: Vec<Self> = parts.into_iter().filter(|part| part.width > 0).collect();
        let base = parts.iter().map(|part| part.base).max().unwrap_or(0);
        let below = parts.iter().map(Self::below).max().unwrap_or(1);
        let mut rows = vec![String::new(); base + below];
        for part in &parts {
            let top = base - part.base;
            for (index, row) in rows.iter_mut().enumerate() {
                match index
                    .checked_sub(top)
                    .and_then(|index| part.rows.get(index))
                {
                    Some(text) => row.push_str(text),
                    None => row.push_str(&" ".repeat(part.width)),
                }
            }
        }
        Self::new(rows, base)
    }

    /// 上下叠放并居中，对齐 `parts[base]` 的基线。
    fn stack(parts: &[Self], base: usize) -> Self {
        let width = parts.iter().map(|part| part.width).max().unwrap_or(0);
        let above: usize = parts[..base].iter().map(Self::height).sum();
        let rows = parts.iter().flat_map(|part| part.centered(width)).collect();
        Self::new(rows, above + parts[base].base)
    }
}

/// 占屏幕上的几列。
pub(super) fn width(row: &str) -> usize {
    row.width()
}

/// 排成几行，一样宽。
pub(super) fn block(nodes: &[ParseNode]) -> Option<Vec<String>> {
    Some(Layout { is_flat: false }.list(nodes, false)?.rows)
}

/// 压成一行。
pub(super) fn inline(nodes: &[ParseNode]) -> Option<String> {
    let block = Layout { is_flat: true }.list(nodes, false)?;
    (block.height() == 1).then(|| block.rows[0].trim().to_string())
}

struct Layout {
    /// 只能占一行：分数写成 a/b，上下标没有对应字符时写成 ^( )。
    is_flat: bool,
}

impl Layout {
    /// `is_tight`：在上下标里，运算符两边不留空。
    fn list(&self, nodes: &[ParseNode], is_tight: bool) -> Option<Block> {
        let mut parts: Vec<Block> = Vec::new();
        // 行首或另一个运算符后面的 - 是负号，不留空。
        let mut can_be_binary = false;
        for (index, node) in nodes.iter().enumerate() {
            let mut part = self.node(node, is_tight)?;
            let family = family(node);
            let touches = |other: Option<&ParseNode>| other.is_some_and(is_factor);
            let before = index.checked_sub(1).and_then(|index| nodes.get(index));
            if self.is_flat
                && matches!(
                    node,
                    ParseNode::GenFrac {
                        left_delim: None,
                        ..
                    }
                )
                && (touches(before) || touches(nodes.get(index + 1)))
            {
                // 和别的因子挨着的分数要括起来：μ₀(∂E/∂t)。
                part = Block::join(vec![Block::line("("), part, Block::line(")")]);
            }
            // 分数两边空一格，免得横线和旁边的减号、下标连上。
            let is_bar = |node: &ParseNode| {
                !self.is_flat
                    && matches!(
                        node,
                        ParseNode::GenFrac {
                            left_delim: None,
                            ..
                        }
                    )
            };
            let ends_blank = |parts: &[Block]| {
                parts
                    .last()
                    .is_none_or(|last| last.rows[last.base].ends_with(' '))
            };
            if (is_bar(node) || before.is_some_and(is_bar)) && !ends_blank(&parts) {
                parts.push(Block::line(" "));
            }
            let spaces = match family {
                Some(AtomFamily::Bin) if can_be_binary => (1, 1),
                Some(AtomFamily::Rel) => (1, 1),
                Some(AtomFamily::Punct) => (0, 1),
                _ if is_function(node) => {
                    let opens = nodes.get(index + 1).is_some_and(|next| {
                        matches!(next, ParseNode::LeftRight { .. })
                            || matches!(family_of(next), Some(AtomFamily::Open))
                    });
                    (usize::from(can_be_binary), usize::from(!opens))
                }
                _ => (0, 0),
            };
            let is_last = index + 1 == nodes.len();
            if !is_tight && spaces != (0, 0) {
                if spaces.0 == 1 && !ends_blank(&parts) {
                    parts.push(Block::line(" "));
                }
                parts.push(std::mem::take(&mut part));
                if spaces.1 == 1 && !is_last {
                    parts.push(Block::line(" "));
                }
            } else {
                parts.push(part);
            }
            parts.retain(|part| part.width > 0);
            if !matches!(node, ParseNode::SpacingNode { .. } | ParseNode::Kern { .. }) {
                can_be_binary = !matches!(
                    family,
                    Some(AtomFamily::Bin | AtomFamily::Rel | AtomFamily::Open | AtomFamily::Punct)
                );
            }
        }
        Some(Block::join(parts))
    }

    fn node(&self, node: &ParseNode, is_tight: bool) -> Option<Block> {
        use ParseNode as N;
        Some(match node {
            N::Atom { mode, text, .. }
            | N::MathOrd { mode, text, .. }
            | N::TextOrd { mode, text, .. }
            | N::OpToken { mode, text, .. } => Block::line(symbol(text, *mode)?),
            N::SpacingNode { text, .. } => Block::line(match text.as_str() {
                "\\nobreak" | "\\allowbreak" => "",
                _ => " ",
            }),
            N::Kern { dimension, .. } => {
                let em = match dimension.unit.as_str() {
                    "mu" => dimension.number / 18.0,
                    "em" => dimension.number,
                    "ex" => dimension.number * 0.43,
                    _ => dimension.number / 10.0,
                };
                // 最窄的 \, 也留一格，否则 dx 会和前面的式子连在一起。
                let is_visible = em > 0.15;
                Block::line(" ".repeat((em * 2.0).round().max(f64::from(is_visible)) as usize))
            }
            N::OrdGroup { body, .. }
            | N::Styling { body, .. }
            | N::Sizing { body, .. }
            | N::Color { body, .. }
            | N::MClass { body, .. }
            | N::HBox { body, .. }
            | N::Pmb { body, .. }
            | N::Html { body, .. }
            | N::Href { body, .. }
            | N::HtmlMathMl { html: body, .. }
            | N::Text { body, .. } => self.list(body, is_tight)?,
            N::MathChoice { display, text, .. } => {
                self.list(if self.is_flat { text } else { display }, is_tight)?
            }
            N::OperatorName { body, .. } => self.list(body, true)?,
            N::Op { name, body, .. } => match (name, body) {
                (Some(name), _) => Block::line(operator(name)?),
                (None, Some(body)) => self.list(body, is_tight)?,
                (None, None) => return None,
            },
            N::Font { font, body, .. } => {
                let mut block = self.node(body, is_tight)?;
                for row in &mut block.rows {
                    *row = row.chars().map(|ch| styled(ch, font)).collect();
                }
                block
            }
            N::VCenter { body, .. }
            | N::RaiseBox { body, .. }
            | N::Lap { body, .. }
            | N::Smash { body, .. }
            | N::Enclose { body, .. } => self.node(body, is_tight)?,
            N::Phantom { body, .. } => {
                let inner = self.list(body, is_tight)?;
                Block::line(" ".repeat(inner.width))
            }
            // 只用来撑高度的空条。
            N::Rule { width, .. } if width.number <= 0.0 => Block::line(""),
            N::VPhantom { .. } | N::NoNumber { .. } | N::Internal { .. } => Block::line(""),
            N::Verb { body, .. } => Block::line(body.as_str()),
            N::DelimSizing { delim, .. } | N::Middle { delim, .. } => {
                Block::line(delimiter(delim)?.to_string())
            }
            N::SupSub { base, sup, sub, .. } => {
                self.scripts(base.as_deref(), sup.as_deref(), sub.as_deref(), is_tight)?
            }
            N::GenFrac {
                numer,
                denom,
                has_bar_line,
                left_delim,
                right_delim,
                ..
            } => {
                let is_plain = left_delim.is_none() && right_delim.is_none();
                if self.is_flat && *has_bar_line && is_plain {
                    let numer = self.grouped(numer, is_tight)?;
                    let mut denom = self.grouped(denom, is_tight)?;
                    if is_product(&denom.rows[0]) {
                        denom = Block::line(format!("({})", denom.rows[0]));
                    }
                    return Some(Block::join(vec![numer, Block::line("/"), denom]));
                }
                let numer = self.node(numer, is_tight)?;
                let denom = self.node(denom, is_tight)?;
                let inner = if self.is_flat {
                    // \binom{n}{k}
                    Block::join(vec![numer, Block::line(" ¦ "), denom])
                } else {
                    let width = numer.width.max(denom.width).max(3);
                    if *has_bar_line {
                        Block::stack(&[numer, Block::line("─".repeat(width)), denom], 1)
                    } else {
                        Block::stack(&[numer, Block::line(" "), denom], 1)
                    }
                };
                let left = left_delim.as_deref().unwrap_or(".");
                let right = right_delim.as_deref().unwrap_or(".");
                fenced(left, inner, right)?
            }
            N::Sqrt { body, index, .. } => {
                let degree = match index {
                    Some(index) => Some(self.node(index, true)?),
                    None => None,
                };
                self.root(self.node(body, is_tight)?, degree)?
            }
            N::Accent { label, base, .. } => self.accent(label, self.node(base, is_tight)?)?,
            N::Overline { body, .. } => self.accent("\\overline", self.node(body, is_tight)?)?,
            N::AccentUnder { base: body, .. } | N::Underline { body, .. } => {
                let body = self.node(body, is_tight)?;
                if self.is_flat {
                    combine(&body, '\u{332}')
                } else {
                    let line = Block::line("‾".repeat(body.width));
                    Block::stack(&[body, line], 0)
                }
            }
            N::HorizBrace { is_over, base, .. } => {
                let body = self.node(base, is_tight)?;
                if self.is_flat {
                    return Some(body);
                }
                let brace = Block::line(brace(body.width, *is_over));
                if *is_over {
                    Block::stack(&[brace, body], 1)
                } else {
                    Block::stack(&[body, brace], 0)
                }
            }
            N::XArrow {
                label, body, below, ..
            } => {
                let above = self.node(body, true)?;
                let below = match below {
                    Some(below) => self.node(below, true)?,
                    None => Block::line(""),
                };
                let width = above.width.max(below.width) + 2;
                let arrow = Block::line(match label.contains("left") {
                    true => format!("←{}", "─".repeat(width - 1)),
                    false => format!("{}→", "─".repeat(width - 1)),
                });
                if self.is_flat {
                    let start = Block::line("─");
                    let end = Block::line("→");
                    return Some(Block::join(vec![start, above, end]));
                }
                let has_below = below.width > 0;
                let mut parts = vec![above, arrow];
                parts.extend(has_below.then_some(below));
                Block::stack(&parts, 1)
            }
            N::LeftRight {
                body, left, right, ..
            } => fenced(left, self.list(body, is_tight)?, right)?,
            N::Array { body, cols, .. } => {
                let aligns = cols.iter().flatten().filter_map(|col| col.align.as_deref());
                let aligns: Vec<char> = aligns.filter_map(|align| align.chars().next()).collect();
                self.table(body, &aligns)?
            }
            N::Tag { body, tag, .. } => {
                let tag = self.list(tag, true)?;
                let open = Block::line("  (");
                Block::join(vec![
                    self.list(body, is_tight)?,
                    open,
                    tag,
                    Block::line(")"),
                ])
            }
            _ => return None,
        })
    }

    /// 不止一项时加括号：(a+b)/c。
    fn grouped(&self, node: &ParseNode, is_tight: bool) -> Option<Block> {
        let mut block = self.node(node, is_tight)?;
        if block.height() == 1 {
            block = Block::line(block.rows[0].trim());
        }
        let text = block.rows[block.base].trim();
        let is_single = text.chars().all(|ch| ch.is_alphanumeric() || is_mark(ch));
        if is_single {
            return Some(block);
        }
        Some(Block::join(vec![Block::line("("), block, Block::line(")")]))
    }

    fn scripts(
        &self,
        base: Option<&ParseNode>,
        sup: Option<&ParseNode>,
        sub: Option<&ParseNode>,
        is_tight: bool,
    ) -> Option<Block> {
        let body = match base {
            Some(base) => self.node(base, is_tight)?,
            None => Block::line(""),
        };
        let render = |node: Option<&ParseNode>| match node {
            Some(node) => self.node(node, true).map(Some),
            None => Some(None),
        };
        let (sup, sub) = (render(sup)?, render(sub)?);
        if self.is_flat && matches!(base, Some(ParseNode::HorizBrace { .. })) {
            let note = sup
                .or(sub)
                .map_or(String::new(), |note| format!(" ({})", note.rows[0]));
            return Some(Block::join(vec![body, Block::line(note)]));
        }
        if !self.is_flat && base.is_some_and(is_integral) {
            // 拼成三行高的积分号，上下限写在它右边。
            let height = |limit: &Option<Block>| limit.as_ref().map_or(0, Block::height);
            if height(&sup) <= 1 && height(&sub) <= 1 {
                let text = |limit: &Option<Block>| {
                    limit
                        .as_ref()
                        .map_or(String::new(), |limit| limit.rows[0].clone())
                };
                let sign = &body.rows[0];
                let middle = if sign == "∫" { "│" } else { sign };
                let rows = [
                    format!("╭{}", text(&sup)),
                    middle.to_string(),
                    format!("╯{}", text(&sub)),
                ];
                return Some(Block::new(rows.into(), 1));
            }
        }
        if !self.is_flat && base.is_some_and(has_limits) {
            let empty = || Block::line("");
            let has_sup = sup.is_some();
            let mut parts = Vec::from_iter(sup);
            parts.push(body);
            parts.extend(sub);
            parts.retain(|part| part.width > 0 || part.height() > 1);
            if parts.is_empty() {
                return Some(empty());
            }
            return Some(Block::stack(&parts, usize::from(has_sup)));
        }
        // ′ 本来就是上标的样子。
        let as_line = |block: &Option<Block>, map: fn(char) -> Option<char>| match block {
            None => Some(String::new()),
            Some(block) if block.height() == 1 => {
                let text = block.rows[0].trim();
                text.chars().map(map).collect::<Option<String>>()
            }
            Some(_) => None,
        };
        let (small_sup, small_sub) = (as_line(&sup, superscript), as_line(&sub, subscript));
        if let (Some(sup), Some(sub)) = (&small_sup, &small_sub) {
            if self.is_flat || body.height() == 1 || sup.is_empty() && sub.is_empty() {
                return Some(Block::join(vec![body, Block::line(format!("{sub}{sup}"))]));
            }
        }
        if self.is_flat {
            let spell =
                |mark: &str, block: Option<Block>, small: Option<String>| match (small, block) {
                    (Some(small), _) => small,
                    (None, Some(block)) => match block.rows[0].trim() {
                        text if text.width() == 1 => format!("{mark}{text}"),
                        text => format!("{mark}({text})"),
                    },
                    (None, None) => String::new(),
                };
            let sub = spell("_", sub, small_sub);
            let sup = spell("^", sup, small_sup);
            // 拼写出来的上下标后面空一格，∇_θ L 不会读成 ∇_(θL)。
            return Some(Block::join(vec![body, Block::line(sub + &sup + " ")]));
        }
        // 上标的最后一行紧贴在底的上方，下标的第一行紧贴在底的下方。
        let sup = sup.unwrap_or_default();
        let sub = sub.unwrap_or_default();
        let width = sup.width.max(sub.width);
        let mut rows = sup.aligned(width, 'l');
        let base = body.base + sup.height();
        rows.extend(std::iter::repeat_n(" ".repeat(width), body.height()));
        rows.extend(sub.aligned(width, 'l'));
        let side = Block::new(rows, base);
        Some(Block::join(vec![body, side]))
    }

    fn root(&self, body: Block, degree: Option<Block>) -> Option<Block> {
        let degree = match &degree {
            None => String::new(),
            Some(degree) if degree.height() == 1 => {
                let small: Option<String> = degree.rows[0].chars().map(superscript).collect();
                small?
            }
            Some(_) => return None,
        };
        if self.is_flat || body.height() == 1 {
            let text = body.rows[0].trim();
            let is_single = text.chars().all(|ch| ch.is_alphanumeric() || is_mark(ch));
            return Some(Block::line(match is_single {
                true => format!("{degree}√{text}"),
                false => format!("{degree}√({text})"),
            }));
        }
        let lead = degree.width();
        let mut rows = vec![format!("{} ┌{}", " ".repeat(lead), "─".repeat(body.width))];
        let last = body.height() - 1;
        for (index, row) in body.rows.iter().enumerate() {
            rows.push(match index == last {
                true => format!("{degree}╲│{row}"),
                false => format!("{} │{row}", " ".repeat(lead)),
            });
        }
        Some(Block::new(rows, body.base + 1))
    }

    fn accent(&self, label: &str, body: Block) -> Option<Block> {
        let mark = match label {
            "\\hat" | "\\widehat" | "\\^" => '\u{302}',
            "\\tilde" | "\\widetilde" | "\\~" => '\u{303}',
            "\\bar" | "\\overline" | "\\=" => '\u{305}',
            "\\vec" | "\\overrightarrow" => '\u{20d7}',
            "\\overleftarrow" => '\u{20d6}',
            "\\dot" | "\\." => '\u{307}',
            "\\ddot" | "\\\"" => '\u{308}',
            "\\acute" | "\\'" => '\u{301}',
            "\\grave" | "\\`" => '\u{300}',
            "\\check" | "\\widecheck" | "\\v" => '\u{30c}',
            "\\breve" | "\\u" => '\u{306}',
            "\\mathring" | "\\r" => '\u{30a}',
            _ => return None,
        };
        // 一两个字母用附加符号，更长的在上面画一条线。
        if self.is_flat || body.height() == 1 && body.width <= 2 {
            return Some(combine(&body, mark));
        }
        let line = match mark {
            '\u{305}' => "_".repeat(body.width),
            '\u{20d7}' => format!("{}→", "─".repeat(body.width - 1)),
            '\u{20d6}' => format!("←{}", "─".repeat(body.width - 1)),
            '\u{303}' => "~".repeat(body.width),
            _ => "^".to_string(),
        };
        Some(Block::stack(&[Block::line(line), body], 1))
    }

    fn table(&self, rows: &[Vec<ParseNode>], aligns: &[char]) -> Option<Block> {
        let render = |row: &Vec<ParseNode>| row.iter().map(|cell| self.node(cell, false)).collect();
        let rows: Vec<Vec<Block>> = rows.iter().map(render).collect::<Option<_>>()?;
        if self.is_flat {
            let join = |row: &Vec<Block>| {
                let mut line = String::new();
                for (column, cell) in row.iter().enumerate() {
                    let align = |column: usize| aligns.get(column).copied().unwrap_or('c');
                    if !line.is_empty() {
                        let pair = align(column - 1) == 'r' && align(column) == 'l';
                        line.push_str(if pair { " " } else { ", " });
                    }
                    line.push_str(cell.rows[0].trim());
                }
                line
            };
            let rows: Vec<String> = rows
                .iter()
                .map(join)
                .filter(|row| !row.is_empty())
                .collect();
            return Some(Block::line(rows.join("; ")));
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let width = |column: usize| {
            rows.iter()
                .filter_map(|row| Some(row.get(column)?.width))
                .max()
        };
        let widths: Vec<usize> = (0..columns)
            .map(|column| width(column).unwrap_or(0))
            .collect();
        // `&=` 前后的两列（右对齐接左对齐）本来是一个式子，只隔一格。
        let align = |column: usize| aligns.get(column).copied().unwrap_or('c');
        let is_tall = rows.iter().flatten().any(|cell| cell.height() > 1);
        let mut lines: Vec<String> = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let mut parts = Vec::new();
            for (column, cell) in row.iter().enumerate() {
                if column > 0 {
                    let pair = align(column - 1) == 'r' && align(column) == 'l';
                    parts.push(Block::line(if pair { " " } else { "  " }));
                }
                let rows = cell.aligned(widths[column], align(column));
                parts.push(Block::new(rows, cell.base));
            }
            let row = Block::join(parts);
            if index > 0 && is_tall {
                lines.push(String::new());
            }
            lines.extend(row.rows);
        }
        let base = (lines.len().max(1) - 1) / 2;
        Some(Block::new(lines, base))
    }
}

/// 在两边加括号，高的用几个字符拼起来。
fn fenced(left: &str, mut body: Block, right: &str) -> Option<Block> {
    if body.height() == 1 {
        body = Block::line(body.rows[0].trim());
    }
    let (left, right) = (delimiter(left)?, delimiter(right)?);
    let column = |mark: char| {
        let height = body.height();
        if mark == '\0' {
            return Some(Block::line(""));
        }
        if height == 1 {
            return Some(Block::line(mark.to_string()));
        }
        let middle = body.base.clamp(1, (height - 2).max(1));
        // 上端、中段、下端，花括号还有中间那一节。用制表符拼：终端自己画它们，行高调过也不断开。
        let (top, fill, bottom, center) = match mark {
            '(' => ('╭', '│', '╰', '│'),
            ')' => ('╮', '│', '╯', '│'),
            '[' => ('┌', '│', '└', '│'),
            ']' => ('┐', '│', '┘', '│'),
            '{' => ('╭', '│', '╰', '┤'),
            '}' => ('╮', '│', '╯', '├'),
            '|' => ('│', '│', '│', '│'),
            '‖' => ('║', '║', '║', '║'),
            '⌊' => ('│', '│', '└', '│'),
            '⌋' => ('│', '│', '┘', '│'),
            '⌈' => ('┌', '│', '│', '│'),
            '⌉' => ('┐', '│', '│', '│'),
            _ => {
                let mut rows = vec![" ".to_string(); height];
                rows[body.base] = mark.to_string();
                return Some(Block::new(rows, body.base));
            }
        };
        let row = |index: usize| match index {
            0 => top,
            _ if index == height - 1 => bottom,
            _ if index == middle => center,
            _ => fill,
        };
        let rows = (0..height).map(|index| row(index).to_string()).collect();
        Some(Block::new(rows, body.base))
    };
    let (left, right) = (column(left)?, column(right)?);
    // 花括号和内容之间空一格，cases 才不挤。
    let gap = || Block::line(if body.height() > 1 { " " } else { "" });
    let has = |side: &Block| side.width > 0;
    let mut parts = Vec::new();
    if has(&left) {
        parts.extend([left, gap()]);
    }
    let has_right = has(&right);
    parts.push(body.clone());
    if has_right {
        parts.extend([gap(), right]);
    }
    Some(Block::join(parts))
}

/// `.` 是没有括号，用 `\0` 表示。
fn delimiter(name: &str) -> Option<char> {
    Some(match name {
        "." | "" => '\0',
        "\\{" | "\\lbrace" => '{',
        "\\}" | "\\rbrace" => '}',
        "\\|" | "\\Vert" | "\\lVert" | "\\rVert" => '‖',
        "|" | "\\vert" | "\\lvert" | "\\rvert" => '|',
        "\\lbrack" => '[',
        "\\rbrack" => ']',
        "<" | "\\langle" => '⟨',
        ">" | "\\rangle" => '⟩',
        _ => symbol(name, Mode::Math)?.chars().next()?,
    })
}

fn symbol(name: &str, mode: Mode) -> Option<String> {
    let table = match mode {
        Mode::Math => SymbolMode::Math,
        Mode::Text => SymbolMode::Text,
    };
    // 符号表里 - 是数学减号，' 是上标的撇。
    Some(match name {
        "-" => "-".to_string(),
        "\\prime" => "′".to_string(),
        "\\cdotp" => "·".to_string(),
        "\\infty" => "∞".to_string(),
        _ => match get_symbol(name, table).and_then(|info| info.codepoint) {
            Some(ch) => ch.to_string(),
            None if name.starts_with('\\') && name.len() > 1 => return None,
            None => name.to_string(),
        },
    })
}

fn operator(name: &str) -> Option<String> {
    let letters = name.trim_start_matches('\\');
    symbol(name, Mode::Math).or_else(|| {
        let is_word = !letters.is_empty() && letters.chars().all(|ch| ch.is_ascii_alphabetic());
        is_word.then(|| match letters {
            "limsup" => "lim sup".to_string(),
            "liminf" => "lim inf".to_string(),
            _ => letters.to_string(),
        })
    })
}

/// 直接写在分数旁边、看起来像相乘的内容。
fn is_factor(node: &ParseNode) -> bool {
    match node {
        ParseNode::MathOrd { .. } | ParseNode::TextOrd { .. } | ParseNode::LeftRight { .. } => true,
        ParseNode::GenFrac { .. } | ParseNode::Sqrt { .. } | ParseNode::Accent { .. } => true,
        ParseNode::Font { .. } | ParseNode::OrdGroup { .. } => true,
        ParseNode::SupSub {
            base: Some(base), ..
        } => is_factor(base),
        _ => false,
    }
}

fn family_of(node: &ParseNode) -> Option<AtomFamily> {
    match node {
        ParseNode::Atom { family, .. } => Some(*family),
        _ => None,
    }
}

fn family(node: &ParseNode) -> Option<AtomFamily> {
    match node {
        ParseNode::MClass { mclass, .. } => match mclass.as_str() {
            "mrel" => Some(AtomFamily::Rel),
            "mbin" => Some(AtomFamily::Bin),
            _ => None,
        },
        ParseNode::XArrow { .. } => Some(AtomFamily::Rel),
        ParseNode::SupSub {
            base: Some(base), ..
        } => family_of(base),
        _ => family_of(node),
    }
}

/// `\sin`、`\lim`、`\sum` 这类，和后面的内容之间要空一格。
fn is_function(node: &ParseNode) -> bool {
    match node {
        ParseNode::Op { .. } | ParseNode::OperatorName { .. } => true,
        ParseNode::SupSub {
            base: Some(base), ..
        } => is_function(base),
        _ => false,
    }
}

/// 上下限要写在正上方和正下方的。
fn has_limits(node: &ParseNode) -> bool {
    match node {
        ParseNode::Op { limits, .. } => *limits,
        ParseNode::OperatorName { limits, .. } => *limits,
        ParseNode::HorizBrace { .. } => true,
        _ => false,
    }
}

fn is_integral(node: &ParseNode) -> bool {
    let ParseNode::Op {
        name: Some(name),
        limits: false,
        ..
    } = node
    else {
        return false;
    };
    matches!(name.as_str(), "\\int" | "\\oint" | "\\iint" | "\\iiint")
}

/// 分母是几项相乘：x/2σ² 会被读成 (x/2)σ²，要写成 x/(2σ²)。dx、∂t 算一项。
fn is_product(text: &str) -> bool {
    if text.starts_with('(') {
        return false;
    }
    let text = text.strip_prefix(['d', '∂']).unwrap_or(text);
    let is_letter = |ch: &char| ch.is_alphabetic() && ch.width() == Some(1) && !is_script(*ch);
    let letters = text.chars().filter(is_letter).count();
    let has_number = text.starts_with(|ch: char| ch.is_ascii_digit());
    letters + usize::from(has_number) > 1
}

fn is_script(ch: char) -> bool {
    superscript_digit(ch)
        || ('\u{2070}'..='\u{209c}').contains(&ch)
        || ('\u{1d2c}'..='\u{1dbf}').contains(&ch)
}

fn is_mark(ch: char) -> bool {
    ch.width() == Some(0) || superscript_digit(ch) || "′∞∂∇√".contains(ch)
}

fn superscript_digit(ch: char) -> bool {
    "⁰¹²³⁴⁵⁶⁷⁸⁹ⁿⁱᵀ₀₁₂₃₄₅₆₇₈₉".contains(ch)
}

fn combine(body: &Block, mark: char) -> Block {
    let mut body = body.clone();
    let mut top = String::new();
    for ch in body.rows[0].chars() {
        top.push(ch);
        // 已经带着的附加符号不算字，不然套几层就翻几倍。
        if ch != ' ' && ch.width() != Some(0) {
            top.push(mark);
        }
    }
    body.rows[0] = top;
    body
}

fn brace(width: usize, is_over: bool) -> String {
    let (left, middle, right) = if is_over {
        ('╭', '┴', '╮')
    } else {
        ('╰', '┬', '╯')
    };
    if width < 3 {
        return if is_over { "⏞" } else { "⏟" }.repeat(width.max(1));
    }
    let before = (width - 3) / 2;
    let after = width - 3 - before;
    format!(
        "{left}{}{middle}{}{right}",
        "─".repeat(before),
        "─".repeat(after)
    )
}

fn superscript(ch: char) -> Option<char> {
    const FROM: &str = "0123456789+-−=()abcdefghijklmnoprstuvwxyzABDEGHIJKLMNOPRTUVW⊤βγδθφχ′∗*∘ ";
    const TO: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁻⁼⁽⁾ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻᴬᴮᴰᴱᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾᴿᵀᵁⱽᵂᵀᵝᵞᵟᶿᵠᵡ′**° ";
    mapped(ch, FROM, TO)
}

fn subscript(ch: char) -> Option<char> {
    const FROM: &str = "0123456789+-−=()aehijklmnoprstuvxβγρφχ, ";
    const TO: &str = "₀₁₂₃₄₅₆₇₈₉₊₋₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓᵦᵧᵨᵩᵪ, ";
    mapped(ch, FROM, TO)
}

fn mapped(ch: char, from: &str, to: &str) -> Option<char> {
    let index = from.chars().position(|known| known == ch)?;
    to.chars().nth(index)
}

/// `\mathbb{R}` → ℝ，`\mathcal{L}` → ℒ；粗体、正体、斜体字母不变。
fn styled(ch: char, font: &str) -> char {
    let offset = |upper: u32, lower: u32| match ch {
        'A'..='Z' => char::from_u32(upper + ch as u32 - 'A' as u32),
        'a'..='z' => char::from_u32(lower + ch as u32 - 'a' as u32),
        _ => None,
    };
    let special = |from: &str, to: &str| mapped(ch, from, to);
    let found = match font {
        "mathbb" => special("CHNPQRZ", "ℂℍℕℙℚℝℤ").or_else(|| offset(0x1D538, 0x1D552)),
        "mathcal" | "mathscr" => {
            special("BEFHILMR", "ℬℰℱℋℐℒℳℛ").or_else(|| offset(0x1D49C, 0x1D4B6))
        }
        "mathfrak" => special("CHIRZ", "ℭℌℑℜℨ").or_else(|| offset(0x1D504, 0x1D51E)),
        _ => None,
    };
    found.unwrap_or(ch)
}
