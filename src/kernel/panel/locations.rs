use std::path::PathBuf;

// 字段顺序就是排序顺序：同一文件的位置排在一起。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocationItem {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}
