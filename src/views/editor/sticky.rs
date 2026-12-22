//! 函数头固定在顶部：滚进一个很长的函数里，它的第一行仍留在屏幕最上面。

use crate::kernel::editor::{
    outline_ancestors_at, EditorTabState, EditorViewportState, OutlineItem, ScreenRow,
};

/// 最多固定几层，比如 `mod`、`impl` 和 `fn`。
const MAX_STICKY: usize = 3;
/// 正文比这更矮时，行数留给正文。
const MIN_HEIGHT: usize = 15;

/// 屏幕上从上到下是源码的哪几行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenLines {
    pub rows: Vec<ScreenRow>,
    /// 开头的几行是固定住的函数头，不是滚到这里的。
    pub sticky: usize,
}

impl ScreenLines {
    /// 滚动到 `view` 时的样子。`outline` 是空的就不固定函数头。
    pub fn new(tab: &EditorTabState, outline: &[OutlineItem], view: &EditorViewportState) -> Self {
        let mut rows = tab.screen_rows(view);
        let mut sticky = 0;
        // Markdown 的标题已经写在路径导航里，不再占正文的地方。
        if view.height >= MIN_HEIGHT && !tab.is_markdown() {
            while sticky < MAX_STICKY.min(rows.len()) {
                let covered = rows[sticky].line;
                let header = header_above(tab, outline, covered, sticky);
                // 光标所在的行不能被盖住。
                let Some(header) = header.filter(|_| !tab.has_cursor_on(covered)) else {
                    break;
                };
                rows[sticky] = ScreenRow::text(header);
                sticky += 1;
            }
        }
        Self { rows, sticky }
    }
}

/// 从外往里数第 `level` 层包着 `line` 的声明写在哪一行；就在 `line` 或者更下面时没有。
fn header_above(
    tab: &EditorTabState,
    outline: &[OutlineItem],
    line: usize,
    level: usize,
) -> Option<usize> {
    let ancestors = outline_ancestors_at(outline, line);
    let item = &outline[*ancestors.get(level)?];
    // Java 的注解算在声明里，要跳过它才是函数头。
    let is_annotation = |line: &usize| tab.buffer.line(*line).trim_start().starts_with('@');
    let header = (item.line..=item.end_line).find(|line| !is_annotation(line))?;
    (header < line).then_some(header)
}

#[cfg(test)]
#[path = "../../../tests/unit/views/editor/sticky.rs"]
mod tests;
