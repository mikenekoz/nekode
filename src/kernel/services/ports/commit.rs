//! 一次提交：给人看的信息，和它跟谁比。

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// 写全了的哈希。
    pub hash: String,
    /// 在这个仓库里认得出来的短写。
    pub short: String,
    /// 和哪次提交比，也就是第一个父提交；仓库的第一次提交没有。
    pub base: Option<String>,
    pub is_merge: bool,
    pub author: String,
    /// 什么时候写的，例如 `2026-12-20 14:03`。
    pub date: String,
    /// 离现在多久，例如 `2 days ago`。
    pub age: String,
    pub subject: String,
    /// 标题以外的说明，可能是空的。
    pub body: String,
}
