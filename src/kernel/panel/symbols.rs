use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolItem {
    pub name: String,
    pub detail: Option<String>,
    pub kind: u32,
    pub level: usize,
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}
