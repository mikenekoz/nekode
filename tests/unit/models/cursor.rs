use super::*;

/// 每个光标的（选区另一头，位置）。
fn merge(cursors: &[(Pos, Pos)]) -> Vec<(Pos, Pos)> {
    let cursors = cursors
        .iter()
        .map(|(from, at)| Cursor::selecting(*from, *at));
    let shown = |cursor: Cursor| {
        let anchor = cursor.selected().map_or(cursor.pos, Selection::anchor);
        (anchor, cursor.pos)
    };
    let merged = merge_overlapping(cursors.collect());
    merged.into_iter().map(shown).collect()
}

#[test]
fn overlapping_cursors_become_one() {
    let at = |col| ((0, col), (0, col));
    let select = |from, to| ((0, from), (0, to));
    // 主光标排第一，其余按位置排。
    assert_eq!(merge(&[at(5), at(9), at(1), at(1)]), [at(5), at(1), at(9)]);
    // 落在选区里的光标并进选区，紧挨着的不算。
    assert_eq!(merge(&[select(2, 5), at(3)]), [select(2, 5)]);
    assert_eq!(merge(&[at(3), select(2, 5)]), [select(2, 5)]);
    assert_eq!(merge(&[at(2), select(2, 5)]), [select(2, 5)]);
    assert_eq!(merge(&[select(2, 5), at(5)]), [select(2, 5), at(5)]);
    assert_eq!(merge(&[select(0, 2), select(2, 4)]).len(), 2);
    // 方向听主光标的。
    assert_eq!(merge(&[select(5, 2), select(0, 4)]), [select(5, 0)]);
    assert_eq!(merge(&[select(0, 4), select(5, 2)]), [select(0, 5)]);
    // 一连串都碰在一起。
    assert_eq!(
        merge(&[select(8, 9), select(0, 3), select(2, 5), select(4, 6)]),
        [select(8, 9), select(0, 6)]
    );
}

#[test]
fn selected_columns_of_a_row() {
    let selections = [
        Selection::between((0, 1), (0, 3)),
        Selection::between((0, 5), (0, 2)),
        Selection::between((0, 7), (2, 1)),
        Selection::between((3, 4), (3, 4)),
    ];
    let columns = |row| selected_columns(&selections, row);
    assert_eq!(columns(0), [(1, 5), (7, usize::MAX)]);
    assert_eq!(columns(1), [(0, usize::MAX)]);
    assert_eq!(columns(2), [(0, 1)]);
    assert_eq!(columns(3), []);
}
