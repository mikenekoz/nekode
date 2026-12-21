//! 单行输入框的编辑。`cursor` 是字节偏移，始终落在字符边界上。

fn previous_boundary(text: &str, cursor: usize) -> Option<usize> {
    let (index, _) = text[..cursor].char_indices().next_back()?;
    Some(index)
}

pub fn insert(text: &mut String, cursor: &mut usize, ch: char) {
    text.insert(*cursor, ch);
    *cursor += ch.len_utf8();
}

pub fn backspace(text: &mut String, cursor: &mut usize) -> bool {
    let Some(previous) = previous_boundary(text, *cursor) else {
        return false;
    };
    text.remove(previous);
    *cursor = previous;
    true
}

pub fn move_left(text: &str, cursor: &mut usize) -> bool {
    let Some(previous) = previous_boundary(text, *cursor) else {
        return false;
    };
    *cursor = previous;
    true
}

pub fn move_right(text: &str, cursor: &mut usize) -> bool {
    let Some(next) = text[*cursor..].chars().next() else {
        return false;
    };
    *cursor += next.len_utf8();
    true
}

#[cfg(test)]
#[path = "../../tests/unit/core/text_input.rs"]
mod tests;
