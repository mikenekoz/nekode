//! 把一段代码写成能贴到别处的文字：在哪个文件第几行，外面围上代码围栏。

use super::language::LanguageId;
use std::ops::Range;

/// `文件:行号`，几行写成 `文件:首行-末行`。`rows` 从 0 数起，写出来从 1 数起。
pub fn location(file: &str, rows: &Range<usize>) -> String {
    match rows.len() {
        0 | 1 => format!("{file}:{}", rows.start + 1),
        _ => format!("{file}:{}-{}", rows.start + 1, rows.end),
    }
}

/// 用围栏围起来的代码，末尾带换行。
pub fn fenced(language: Option<LanguageId>, code: &str) -> String {
    let language = language.map(LanguageId::code_fence).unwrap_or_default();
    // 代码里自己有围栏时，外面的要更长才不会提前结束。
    let inner = code.split(|ch| ch != '`').map(str::len).max();
    let fence = "`".repeat(inner.unwrap_or(0).max(2) + 1);
    format!("{fence}{language}\n{code}\n{fence}\n")
}
