//! 测试里用记号写出正文、光标和选区：`^` 是光标，`~` 是选区的另一头，第一个 `^` 是主光标。

use crate::core::Command;
use crate::kernel::editor::{EditorTabState, TabId};
use crate::kernel::services::ports::EditorConfig;
use crate::models::Cursor;

pub(super) fn open(path: &str, marked: &str) -> EditorTabState {
    let mut text = String::new();
    // 每个光标的（选区另一头，位置），都是字符偏移。
    let mut cursors: Vec<(usize, usize)> = Vec::new();
    let mut anchor = None;
    let mut len = 0;
    for (index, ch) in marked.char_indices() {
        match ch {
            '^' => cursors.push((anchor.take().unwrap_or(len), len)),
            '~' if marked[index + 1..].contains('^') => anchor = Some(len),
            '~' => cursors.last_mut().unwrap().0 = len,
            _ => {
                text.push(ch);
                len += 1;
            }
        }
    }
    let config = EditorConfig::default();
    let mut tab = EditorTabState::from_file(TabId::new(1), path.into(), &text, &config);
    let pos = |offset| tab.buffer.char_to_pos(offset);
    let cursors = cursors
        .iter()
        .map(|(from, at)| Cursor::selecting(pos(*from), pos(*at)));
    let cursors = cursors.collect();
    tab.set_cursors(cursors);
    tab
}

pub(super) fn show(tab: &EditorTabState) -> String {
    let mut marks = Vec::new();
    for cursor in tab.cursors() {
        let at = tab.buffer.pos_to_char(cursor.pos);
        marks.push((at, '^'));
        if let Some(selection) = cursor.selected() {
            marks.push((tab.buffer.pos_to_char(selection.anchor()), '~'));
        }
    }
    marks.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut rope = tab.buffer.rope().clone();
    for (at, mark) in marks {
        rope.insert_char(at, mark);
    }
    rope.to_string()
}

pub(super) fn run(tab: &mut EditorTabState, command: Command) -> bool {
    tab.apply_command(command, 0, &EditorConfig::default()).0
}

/// 逐个按键输入；`\n` 是回车，`\t` 是 Tab，`\u{8}` 是退格。
pub(super) fn type_keys(tab: &mut EditorTabState, keys: &str) {
    for key in keys.chars() {
        run(
            tab,
            match key {
                '\n' => Command::InsertNewline,
                '\t' => Command::InsertTab,
                '\u{8}' => Command::DELETE_BACKWARD,
                ch => Command::InsertChar(ch),
            },
        );
    }
}
