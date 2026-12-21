use super::*;

fn crumbs(parts: &[&str]) -> Vec<Crumb> {
    parts
        .iter()
        .map(|part| Crumb {
            icon: "",
            text: part.to_string(),
            icon_style: UiStyle::default(),
            style: UiStyle::default(),
            item: None,
        })
        .collect()
}

#[test]
fn outer_folders_are_dropped_first() {
    let fit = |width| {
        let mut list = crumbs(&["src", "views", "editor", "render.rs"]);
        let hidden = drop_leading(&mut list, width);
        let texts: Vec<String> = list.into_iter().map(|crumb| crumb.text).collect();
        (hidden, texts.join("/"))
    };
    assert_eq!(fit(32), (false, "src/views/editor/render.rs".to_string()));
    // 省略号本身也占宽度。
    assert_eq!(fit(31), (true, "views/editor/render.rs".to_string()));
    assert_eq!(fit(21), (true, "render.rs".to_string()));
    assert_eq!(fit(3), (true, "render.rs".to_string()));
}
