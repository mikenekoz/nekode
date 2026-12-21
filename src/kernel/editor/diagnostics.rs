//! 标签页里的诊断标记。
//!
//! 语言服务器往往要等保存或停顿之后才重新发布诊断，这期间文字已经变了。所以位置按字符
//! 偏移保存，每次编辑都跟着文字移动，标记始终贴着原来那段代码。

use crate::kernel::services::ports::lsp::lsp_col_to_char_offset_in_line;
use crate::kernel::services::ports::LspPositionEncoding;
use crate::kernel::{ProblemItem, ProblemSeverity};
use crate::models::OpKind;
use ropey::Rope;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabDiagnostic {
    /// 覆盖的字符范围，不为空。
    pub start: usize,
    pub end: usize,
    pub severity: ProblemSeverity,
    pub message: String,
}

/// 按起点排序。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TabDiagnostics {
    items: Vec<TabDiagnostic>,
}

impl TabDiagnostics {
    pub fn from_problems(
        rope: &Rope,
        problems: &[ProblemItem],
        encoding: LspPositionEncoding,
    ) -> Self {
        let mut items: Vec<TabDiagnostic> = problems
            .iter()
            .map(|problem| {
                let range = &problem.range;
                let start = char_offset(rope, range.start_line, range.start_col, encoding);
                let end = char_offset(rope, range.end_line, range.end_col, encoding);
                let (start, end) = visible_range(rope, start, end);
                TabDiagnostic {
                    start,
                    end,
                    severity: problem.severity,
                    message: problem.message.clone(),
                }
            })
            .collect();
        items.sort_by_key(|item| (item.start, item.end));
        Self { items }
    }

    pub fn items(&self) -> &[TabDiagnostic] {
        &self.items
    }

    /// 与 `start..end`（字符偏移）有交集的诊断。
    pub fn in_range(&self, start: usize, end: usize) -> impl Iterator<Item = &TabDiagnostic> {
        let upto = self.items.partition_point(|item| item.start < end);
        self.items[..upto]
            .iter()
            .filter(move |item| item.end > start)
    }

    /// `offset` 处所有诊断的全文，从重到轻，去掉重复的。
    pub fn text_at(&self, offset: usize) -> Option<String> {
        let mut found: Vec<&TabDiagnostic> = self.in_range(offset, offset + 1).collect();
        found.sort_by_key(|item| item.severity);
        found.dedup_by_key(|item| (item.severity, item.message.as_str()));
        let lines: Vec<String> = found
            .iter()
            .map(|item| format!("**{}** {}", item.severity.label(), item.message.trim()))
            .collect();
        (!lines.is_empty()).then(|| lines.join("\n\n"))
    }

    /// 从 `offset` 往后（或往前）最近的一个，走到头就绕回来。提示类的不算问题，跳过。
    pub fn next_from(&self, offset: usize, forward: bool) -> Option<&TabDiagnostic> {
        let mut problems = self
            .items
            .iter()
            .filter(|item| item.severity != ProblemSeverity::Hint);
        if forward {
            let first = problems.clone().next();
            problems.find(|item| item.start > offset).or(first)
        } else {
            let last = problems.clone().next_back();
            problems.rfind(|item| item.start < offset).or(last)
        }
    }

    /// 文字改动之后把标记挪到新位置；整段被删掉的标记一并去掉。
    pub fn apply_edit(&mut self, edit: &OpKind) {
        if self.items.is_empty() {
            return;
        }
        match edit {
            OpKind::Insert { char_offset, text } => {
                self.replace(*char_offset, *char_offset, text.chars().count())
            }
            OpKind::Delete { start, end, .. } => self.replace(*start, *end, 0),
            OpKind::Replace {
                start,
                end,
                inserted,
                ..
            } => self.replace(*start, *end, inserted.chars().count()),
            OpKind::Batch { edits } => {
                for edit in edits {
                    self.replace(edit.start, edit.end, edit.inserted.chars().count());
                }
            }
        }
    }

    fn replace(&mut self, start: usize, end: usize, inserted: usize) {
        self.items.retain_mut(|item| {
            // 紧贴标记左边输入的内容不算进标记，紧贴右边的也不算。
            item.start = if item.start < start {
                item.start
            } else if item.start >= end {
                item.start - (end - start) + inserted
            } else {
                start + inserted
            };
            item.end = if item.end <= start {
                item.end
            } else if item.end >= end {
                item.end - (end - start) + inserted
            } else {
                start
            };
            item.start < item.end
        });
        self.items.sort_by_key(|item| (item.start, item.end));
    }
}

fn char_offset(rope: &Rope, line: u32, col: u32, encoding: LspPositionEncoding) -> usize {
    let line = line as usize;
    if line >= rope.len_lines() {
        return rope.len_chars();
    }
    rope.line_to_char(line) + lsp_col_to_char_offset_in_line(rope.line(line), col, encoding)
}

/// 服务器可能给出空范围（例如“这里缺分号”），扩成一个字符才看得见。
fn visible_range(rope: &Rope, start: usize, end: usize) -> (usize, usize) {
    if end > start {
        return (start, end);
    }
    let at_line_end = start >= rope.len_chars() || matches!(rope.char(start), '\n' | '\r');
    let line_start = rope.line_to_char(rope.char_to_line(start));
    if at_line_end && start > line_start {
        (start - 1, start)
    } else {
        (start, start + 1)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/editor/diagnostics.rs"]
mod tests;
