use super::*;
use crate::kernel::editor::TabId;
use crate::kernel::lsp_status::LspProgressUpdate;
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

fn tab(name: &str, content: &str) -> EditorTabState {
    EditorTabState::from_file(
        TabId::new(1),
        PathBuf::from(name),
        content,
        &EditorConfig::default(),
    )
}

#[test]
fn indent_label_warns_when_the_file_uses_spaces() {
    assert_eq!(
        indent_label(&tab("a.go", "func a() {\n\tb()\n}\n")),
        ("Tab".to_string(), false)
    );
    let (label, mixed) = indent_label(&tab("a.py", "def a():\n    b()\n    c()\n"));
    assert!(mixed && label.ends_with("(file: spaces)"), "{label}");
    // 单个空格多半是注释续行或对齐，不算缩进。
    assert!(!indent_label(&tab("a.c", "/*\n * x\n */\n")).1);
}

fn progress(title: &str, message: Option<&str>, percentage: Option<u32>) -> LspServerStatus {
    let mut status = LspServerStatus::default();
    status.update_task(
        "t".to_string(),
        LspProgressUpdate::Begin {
            title: title.to_string(),
            message: message.map(str::to_string),
            percentage,
        },
    );
    status
}

#[test]
fn task_text_prefers_percentage_and_stays_short() {
    assert_eq!(
        task_text(&progress("Indexing", Some("12/90"), Some(13))).as_deref(),
        Some("Indexing 13%")
    );
    assert_eq!(
        task_text(&progress("Loading", Some("deps"), None)).as_deref(),
        Some("Loading deps")
    );
    let long = task_text(&progress("Loading", Some(&"汉字".repeat(60)), None)).unwrap();
    assert!(long.width() <= MAX_TASK_WIDTH && long.ends_with('…'));
    assert_eq!(task_text(&LspServerStatus::default()), None);
}
