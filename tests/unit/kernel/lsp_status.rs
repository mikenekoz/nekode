use super::*;

fn begin(title: &str) -> LspProgressUpdate {
    LspProgressUpdate::Begin {
        title: title.to_string(),
        message: None,
        percentage: Some(0),
    }
}

#[test]
fn latest_task_is_shown_and_falls_back_when_it_ends() {
    let mut status = LspServerStatus::default();
    assert!(status.update_task("a".into(), begin("Indexing")));
    assert!(status.update_task("b".into(), begin("cargo check")));
    assert_eq!(status.current_task().unwrap().title, "cargo check");

    assert!(status.update_task("b".into(), LspProgressUpdate::End));
    assert_eq!(status.current_task().unwrap().title, "Indexing");
    assert!(status.update_task("a".into(), LspProgressUpdate::End));
    assert_eq!(status.current_task(), None);
}

#[test]
fn report_keeps_fields_the_server_left_out() {
    let mut status = LspServerStatus::default();
    status.update_task("a".into(), begin("Indexing"));
    assert!(status.update_task(
        "a".into(),
        LspProgressUpdate::Report {
            message: Some("3/10 (core)".into()),
            percentage: Some(30),
        }
    ));
    // 什么都没带，等于没变。
    assert!(!status.update_task(
        "a".into(),
        LspProgressUpdate::Report {
            message: None,
            percentage: None,
        }
    ));
    let task = status.current_task().unwrap();
    assert_eq!(task.message.as_deref(), Some("3/10 (core)"));
    assert_eq!(task.percentage, Some(30));
}

#[test]
fn updates_for_unknown_tasks_are_ignored() {
    let mut status = LspServerStatus::default();
    assert!(!status.update_task("x".into(), LspProgressUpdate::End));
    assert!(!status.update_task(
        "x".into(),
        LspProgressUpdate::Report {
            message: None,
            percentage: Some(5),
        }
    ));
    assert_eq!(status.current_task(), None);
}

#[test]
fn stopping_drops_tasks_that_will_never_end() {
    let mut status = LspServerStatus::default();
    assert!(status.set_phase(LspServerPhase::Ready));
    status.update_task("a".into(), begin("Indexing"));
    assert!(status.set_phase(LspServerPhase::Stopped));
    assert_eq!(status.current_task(), None);
    assert!(!status.set_phase(LspServerPhase::Stopped));
}
