use super::*;
use crate::kernel::editor::{outline_for_tab, TabId};
use crate::kernel::services::ports::EditorConfig;
use std::path::PathBuf;

/// 第 0 行是 `impl`，第 1 行是 `fn first`，30 行正文之后，第 34 行是 `fn second`。
fn tab_with_long_functions() -> EditorTabState {
    let body = "        work();\n".repeat(30);
    let text = format!(
        "impl Server {{\n    fn first() {{\n{body}    }}\n\n    fn second() {{\n{body}    }}\n}}\n"
    );
    let path = PathBuf::from("a.rs");
    EditorTabState::from_file(TabId::new(1), path, &text, &EditorConfig::default())
}

fn headers(tab: &EditorTabState, first: usize, height: usize) -> Vec<usize> {
    let view = EditorViewportState {
        line_offset: first,
        height,
        ..Default::default()
    };
    let ScreenLines { rows, sticky } = ScreenLines::new(tab, &outline_for_tab(tab), &view);
    let below = ScreenRow::text(first + sticky);
    assert_eq!(rows[sticky], below, "the rest is not moved");
    rows[..sticky].iter().map(|row| row.line).collect()
}

#[test]
fn headers_of_the_enclosing_functions_stay_on_top() {
    let tab = tab_with_long_functions();
    assert_eq!(headers(&tab, 0, 20), [0; 0], "nothing is scrolled away");
    assert_eq!(
        headers(&tab, 1, 20),
        [0, 1],
        "`fn first` moves down one row"
    );
    assert_eq!(headers(&tab, 10, 20), [0, 1]);
    assert_eq!(headers(&tab, 31, 20), [0, 1], "down to the closing brace");
    assert_eq!(headers(&tab, 32, 20), [0], "`first` has ended");
    assert_eq!(headers(&tab, 50, 20), [0, 34]);
    assert_eq!(
        headers(&tab, 10, 10),
        [0; 0],
        "a short window keeps its rows"
    );
}

#[test]
fn the_line_with_the_cursor_is_never_covered() {
    let mut tab = tab_with_long_functions();
    tab.buffer.set_cursor(11, 0);
    assert_eq!(headers(&tab, 11, 20), [0; 0]);
    assert_eq!(headers(&tab, 10, 20), [0]);
    assert_eq!(headers(&tab, 9, 20), [0, 1]);
}

#[test]
fn annotations_are_not_mistaken_for_the_header() {
    let body = "        work();\n".repeat(30);
    let text = format!("class A {{\n    @Override\n    void run() {{\n{body}    }}\n}}\n");
    let path = PathBuf::from("A.java");
    let tab = EditorTabState::from_file(TabId::new(1), path, &text, &EditorConfig::default());
    assert_eq!(headers(&tab, 10, 20), [0, 2]);
}
