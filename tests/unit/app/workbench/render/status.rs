use super::*;
use crate::kernel::lsp_status::LspProgressUpdate;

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
