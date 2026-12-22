//! 光标。同时有多个时，第一个是主光标。

use super::Selection;

/// 行和列都从 0 开始，列按字素数。
pub type Pos = (usize, usize);

#[derive(Debug, Clone)]
pub struct Cursor {
    pub pos: Pos,
    pub selection: Option<Selection>,
    /// 上下移动时想停在哪一列；经过短行时记着原来的列。
    pub goal_col: Option<usize>,
}

impl Cursor {
    pub fn at(pos: Pos) -> Self {
        Self {
            pos,
            selection: None,
            goal_col: None,
        }
    }

    /// 从 `anchor` 选到 `pos`；两处相同时就是没有选区的光标。
    pub fn selecting(anchor: Pos, pos: Pos) -> Self {
        Self {
            selection: (anchor != pos).then(|| Selection::between(anchor, pos)),
            ..Self::at(pos)
        }
    }

    /// 选中的内容；空选区不算。
    pub fn selected(&self) -> Option<&Selection> {
        self.selection.as_ref().filter(|s| !s.is_empty())
    }

    /// 是不是 vim 的可视模式：光标停在选区里面的字上。
    pub fn follows_caret(&self) -> bool {
        let selection = self.selection.as_ref();
        selection.is_some_and(|s| s.granularity().follows_caret())
    }

    /// 选区动的那一头，没有选区时就是光标。
    pub fn head(&self) -> Pos {
        self.selected().map_or(self.pos, Selection::cursor)
    }

    /// 选区不动的那一头，没有选区时就是光标。
    pub fn tail(&self) -> Pos {
        self.selected().map_or(self.pos, Selection::anchor)
    }

    /// 选区的两端，没有选区时都是光标的位置。
    fn range(&self) -> (Pos, Pos) {
        self.selected()
            .map_or((self.pos, self.pos), Selection::range)
    }

    /// 合并成一个，覆盖两边的选区；方向和目标列听 `self` 的。
    fn union(self, other: &Self) -> Self {
        let (range, other) = (self.range(), other.range());
        let (start, end) = (range.0.min(other.0), range.1.max(other.1));
        if (start, end) == range {
            return self;
        }
        match self.head() < range.1 {
            true => Self::selecting(end, start),
            false => Self::selecting(start, end),
        }
    }
}

/// 把重叠的光标并成一个。主光标仍排在第一，其余按位置排列。
pub fn merge_overlapping(cursors: Vec<Cursor>) -> Vec<Cursor> {
    let mut cursors: Vec<(bool, Cursor)> = cursors
        .into_iter()
        .enumerate()
        .map(|(index, cursor)| (index == 0, cursor))
        .collect();
    cursors.sort_by_key(|(_, cursor)| cursor.range());

    let mut merged: Vec<(bool, Cursor)> = Vec::with_capacity(cursors.len());
    for (is_primary, cursor) in cursors {
        let (start, _) = cursor.range();
        let overlapping = merged.pop_if(|(_, last)| {
            let last = last.range();
            start < last.1 || start == last.0
        });
        merged.push(match overlapping {
            Some((_, last)) if is_primary => (true, cursor.union(&last)),
            Some((had_primary, last)) => (had_primary, last.union(&cursor)),
            None => (is_primary, cursor),
        });
    }
    // 稳定排序，其余的顺序不变。
    merged.sort_by_key(|(is_primary, _)| !is_primary);
    merged.into_iter().map(|(_, cursor)| cursor).collect()
}

/// 这些选区在 `row` 行上覆盖的列，从左到右，接在一起的并成一段。
pub fn selected_columns<'a>(
    selections: impl IntoIterator<Item = &'a Selection>,
    row: usize,
) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = selections
        .into_iter()
        .filter_map(|selection| selection.columns_in_row(row))
        .collect();
    ranges.sort_unstable();
    ranges.dedup_by(|next, last| {
        let touches = next.0 <= last.1;
        if touches {
            last.1 = last.1.max(next.1);
        }
        touches
    });
    ranges
}

#[cfg(test)]
#[path = "../../tests/unit/models/cursor.rs"]
mod tests;
