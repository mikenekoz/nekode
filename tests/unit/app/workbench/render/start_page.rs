use super::*;

#[test]
fn long_paths_keep_the_file_name() {
    assert_eq!(keep_tail("src/main.rs", 20), "src/main.rs");
    assert_eq!(keep_tail("src/app/workbench/main.rs", 10), "…h/main.rs");
    assert_eq!(keep_tail("文档/终端说明.md", 10), "…端说明.md");
    assert_eq!(keep_tail("abc", 0), "…");
}

#[test]
fn logo_rows_line_up() {
    let widths: Vec<_> = LOGO.iter().map(|line| line.width()).collect();
    assert_eq!(widths, [widths[0]; 3]);
}
