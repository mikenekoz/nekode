use super::*;
use crate::kernel::editor::TabId;
use crate::kernel::services::ports::EditorConfig;
use tempfile::tempdir;

fn numbered(count: usize) -> String {
    (0..count).map(|i| format!("fn line{i}() {{}}\n")).collect()
}

fn texts(lines: &[DocLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn shows_lines_around_the_target_with_highlighting() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.rs");
    std::fs::write(&path, numbered(100)).unwrap();

    let mut preview = PreviewState::default();
    let (first, lines) = preview.lines_around(&path, 50, 6, None);
    assert_eq!(first, 48);
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[2].text, "fn line50() {}");
    assert!(!lines[2].spans.is_empty());

    // 靠近文件开头、结尾时不越界。
    let (first, lines) = preview.lines_around(&path, 0, 6, None);
    assert_eq!((first, lines.len()), (0, 6));
    let (_, lines) = preview.lines_around(&path, 99, 6, None);
    assert_eq!(
        texts(lines),
        ["fn line97() {}", "fn line98() {}", "fn line99() {}"]
    );
}

#[test]
fn open_file_shows_unsaved_content() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.rs");
    std::fs::write(&path, "fn old() {}\n").unwrap();
    let tab = EditorTabState::from_file(
        TabId::new(1),
        path.clone(),
        "fn new() {}\n",
        &EditorConfig::default(),
    );
    let mut preview = PreviewState::default();
    let (_, lines) = preview.lines_around(&path, 0, 1, Some(&tab));
    assert_eq!(texts(lines), ["fn new() {}"]);
}

#[test]
fn missing_or_binary_files_do_not_panic() {
    let dir = tempdir().unwrap();
    let mut preview = PreviewState::default();
    let missing = dir.path().join("missing.rs");
    assert!(preview.lines_around(&missing, 3, 5, None).1.is_empty());

    let binary = dir.path().join("b.bin");
    std::fs::write(&binary, [0xff, 0x00, 0x1b, b'\n', 0xfe]).unwrap();
    assert_eq!(preview.lines_around(&binary, 0, 5, None).1.len(), 2);
}

#[test]
fn match_text_drops_indentation_and_marks_the_match() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.rs");
    std::fs::write(&path, "first\n    let 名字 = value;\r\nlast\n").unwrap();
    // 第二行从字节 6 开始；`名字` 在行内第 8 字节，占 6 字节。
    let mat = Match::new(14, 20, 1, 8);

    let mut preview = PreviewState::default();
    let found = preview.match_text(Some(1), &path, &mat).unwrap();
    assert_eq!(found.text, "let 名字 = value;");
    assert_eq!(&found.text[found.start..found.end], "名字");
}

#[test]
fn match_text_survives_cutting_through_a_wide_character() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.txt");
    // 匹配前有 101 字节，往回取 48 字节必然切在某个汉字中间。
    let line = format!("x{}needle{}", "汉".repeat(33), "字".repeat(200));
    let col = 1 + 33 * 3 + 1;
    let line = line.replacen("needle", " needle", 1);
    std::fs::write(&path, &line).unwrap();
    let mat = Match::new(col, col + 6, 0, col);

    let mut preview = PreviewState::default();
    let found = preview.match_text(None, &path, &mat).unwrap();
    assert_eq!(&found.text[found.start..found.end], "needle");
    assert!(!found.text.contains('\u{fffd}'));
}
