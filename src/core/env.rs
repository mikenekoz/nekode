use std::path::PathBuf;

/// 用户的主文件夹。
pub fn home() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    home.map(PathBuf::from)
}

/// 环境变量是否设成了“开”：`1`、`true`、`yes`、`on`，不分大小写。
pub fn flag(key: &str) -> bool {
    std::env::var(key).is_ok_and(|value| {
        ["1", "true", "yes", "on"]
            .iter()
            .any(|on| value.trim().eq_ignore_ascii_case(on))
    })
}
