//! 单行输入框的编辑。`cursor` 是字节偏移，始终落在用户看到的一个字的边上。

use unicode_segmentation::UnicodeSegmentation;

fn previous_boundary(text: &str, cursor: usize) -> Option<usize> {
    let (index, _) = text[..cursor].grapheme_indices(true).next_back()?;
    Some(index)
}

fn next_boundary(text: &str, cursor: usize) -> Option<usize> {
    let next = text[cursor..].graphemes(true).next()?;
    Some(cursor + next.len())
}

pub fn insert(text: &mut String, cursor: &mut usize, inserted: &str) {
    text.insert_str(*cursor, inserted);
    *cursor += inserted.len();
}

pub fn backspace(text: &mut String, cursor: &mut usize) -> bool {
    let Some(previous) = previous_boundary(text, *cursor) else {
        return false;
    };
    text.drain(previous..*cursor);
    *cursor = previous;
    true
}

/// 删掉光标后面的那个字。
pub fn delete(text: &mut String, cursor: usize) -> bool {
    let Some(next) = next_boundary(text, cursor) else {
        return false;
    };
    text.drain(cursor..next);
    true
}

pub fn move_left(text: &str, cursor: &mut usize) -> bool {
    previous_boundary(text, *cursor).is_some_and(|previous| move_to(cursor, previous))
}

pub fn move_right(text: &str, cursor: &mut usize) -> bool {
    next_boundary(text, *cursor).is_some_and(|next| move_to(cursor, next))
}

pub fn move_to(cursor: &mut usize, target: usize) -> bool {
    std::mem::replace(cursor, target) != target
}

#[cfg(test)]
#[path = "../../tests/unit/core/text_input.rs"]
mod tests;
