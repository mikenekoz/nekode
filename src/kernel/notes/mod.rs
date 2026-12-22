//! 看代码时随手写的批注：一段意见，指着一处或几处代码。
//!
//! 写到一半的也在这里，收起批注栏、关掉文件都不会丢。退出就没了，不存盘。

mod place;
mod summary;

pub use place::{moved_rows, Place, Side};
pub use summary::{summary, summary_count};

use crate::core::text_input;
use crate::kernel::ListSelectionState;
use crate::models::diff_edited;
use ropey::Rope;
use rustc_hash::FxHashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: NoteId,
    pub text: String,
    pub places: Vec<Place>,
    /// 还没写好。复制时不带上它。
    pub is_draft: bool,
}

impl Note {
    /// 意见和代码都有了才算写完。
    fn is_complete(&self) -> bool {
        !self.text.trim().is_empty() && !self.places.is_empty()
    }
}

/// 批注栏里正在写的那条。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Writing {
    pub id: NoteId,
    /// 光标在意见里的字节偏移。
    pub cursor: usize,
    /// 选中了哪个位置，按删除键就去掉它；没有就是在写意见。
    pub place: Option<usize>,
}

/// 列表里的一行：一条批注，或它的某个位置。只有一个位置的批注只占一行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteRow {
    pub id: NoteId,
    pub place: Option<usize>,
}

/// 行号旁的标记。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteMark {
    pub id: NoteId,
    pub rows: Range<usize>,
    pub is_changed: bool,
}

impl NoteMark {
    fn new((id, place): (NoteId, &Place)) -> Self {
        Self {
            id,
            rows: place.rows.clone(),
            is_changed: place.is_changed,
        }
    }

    /// 第 `row` 行该显示哪个。几段叠在一起时，从这一行开始的优先，每段的开头都看得到。
    pub fn at(marks: impl Iterator<Item = Self>, row: usize) -> Option<Self> {
        let covering = marks.filter(|mark| mark.rows.contains(&row));
        covering.max_by_key(|mark| mark.rows.start)
    }
}

/// 批注栏里的操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteAction {
    /// 加上这几处代码；批注栏没开着就打开。
    Add(Vec<(Place, Rope)>),
    Open(NoteId),
    Input(String),
    Backspace,
    Delete,
    DeleteToStart,
    CursorLeft,
    CursorRight,
    /// 光标移到意见的第几个字节。
    CursorTo(usize),
    SelectPlace(Option<usize>),
    RemovePlace(usize),
    Save,
    Hide,
    /// 下面三个是列表里的：改选中的、删选中的、全部删掉。
    EditSelected,
    DeleteSelected,
    ClearAll,
}

#[derive(Debug, Default)]
pub struct Notes {
    /// 按写的先后排列。
    notes: Vec<Note>,
    writing: Option<Writing>,
    last_id: u64,
    /// 有批注的文件上次看到的正文，用来算代码挪了几行。
    seen: FxHashMap<PathBuf, Rope>,
    pub list: ListSelectionState<NoteRow>,
}

impl Notes {
    pub fn all(&self) -> &[Note] {
        &self.notes
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn get(&self, id: NoteId) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    fn get_mut(&mut self, id: NoteId) -> Option<&mut Note> {
        self.notes.iter_mut().find(|note| note.id == id)
    }

    /// 批注栏开着时，里面是哪条、光标在哪。
    pub fn writing(&self) -> Option<(&Note, Writing)> {
        let writing = self.writing?;
        Some((self.get(writing.id)?, writing))
    }

    fn writing_mut(&mut self) -> Option<(&mut Note, &mut Writing)> {
        let writing = self.writing.as_mut()?;
        let note = self.notes.iter_mut().find(|note| note.id == writing.id)?;
        Some((note, writing))
    }

    /// 某个文件某一边的所有位置，连同它属于哪条批注。
    pub fn places_in<'a>(
        &'a self,
        path: &'a Path,
        side: Side,
    ) -> impl Iterator<Item = (NoteId, &'a Place)> + 'a {
        let places = self.notes.iter();
        let places = places.flat_map(|note| note.places.iter().map(|place| (note.id, place)));
        places.filter(move |(_, place)| place.side == side && place.path == path)
    }

    pub fn mark_at(&self, path: &Path, side: Side, row: usize) -> Option<NoteMark> {
        NoteMark::at(self.places_in(path, side).map(NoteMark::new), row)
    }

    pub(super) fn marks_in(&self, path: &Path) -> Vec<NoteMark> {
        self.places_in(path, Side::Now).map(NoteMark::new).collect()
    }

    /// 加上按一次 F4 选中的代码，多半只有一处。第一次只是打开批注栏，之后的把编号插到意见里
    /// 正在写的地方。
    pub(super) fn add(&mut self, places: Vec<(Place, Rope)>) {
        for (place, text) in &places {
            if place.side == Side::Now {
                self.follow(&place.path, text);
                self.seen.insert(place.path.clone(), text.clone());
            }
        }
        let draft = self.notes.iter().rfind(|note| note.is_draft);
        let id = self.writing.map(|writing| writing.id);
        let id = id.or_else(|| draft.map(|note| note.id));
        let id = id.unwrap_or_else(|| {
            self.last_id += 1;
            let id = NoteId(self.last_id);
            self.notes.push(Note {
                id,
                text: String::new(),
                places: Vec::new(),
                is_draft: true,
            });
            id
        });
        self.open(id);

        let Some((note, writing)) = self.writing_mut() else {
            return;
        };
        let is_first = note.places.is_empty();
        let mut numbers = Vec::new();
        for (place, _) in places {
            // 同一处再按一次，是想在意见里提到它。
            let known = note.places.iter().position(|known| known.is_same(&place));
            numbers.push(known.unwrap_or(note.places.len()) + 1);
            if known.is_none() {
                note.places.push(place);
            }
        }
        if !is_first {
            let numbers: Vec<_> = numbers.iter().map(|number| format!("[{number}]")).collect();
            insert_words(&mut note.text, &mut writing.cursor, &numbers.join(" "));
        }
        self.update_list();
    }

    /// 在批注栏里打开一条批注，光标在末尾；已经开着时光标不动。
    pub(super) fn open(&mut self, id: NoteId) -> bool {
        if let Some(writing) = self.writing.as_mut().filter(|writing| writing.id == id) {
            return writing.place.take().is_some();
        }
        self.close();
        let Some(note) = self.get(id) else {
            return false;
        };
        self.writing = Some(Writing {
            id,
            cursor: note.text.len(),
            place: None,
        });
        true
    }

    /// 收起批注栏。写了的都留着，什么都没写的才扔掉。
    pub(super) fn close(&mut self) -> bool {
        let Some(writing) = self.writing.take() else {
            return false;
        };
        if let Some(note) = self.get_mut(writing.id) {
            note.is_draft |= !note.is_complete();
        }
        let is_blank = |note: &Note| note.text.trim().is_empty() && note.places.is_empty();
        self.notes.retain(|note| !is_blank(note));
        self.update_list();
        true
    }

    /// 写好了，收起批注栏。还缺东西时不收，返回缺什么。
    pub(super) fn save(&mut self) -> Result<(), &'static str> {
        let Some((note, _)) = self.writing_mut() else {
            return Ok(());
        };
        if note.places.is_empty() {
            return Err("Add some code first");
        }
        if !note.is_complete() {
            return Err("Write something first");
        }
        note.text = note.text.trim().to_string();
        note.is_draft = false;
        self.close();
        Ok(())
    }

    /// 改正在写的意见。
    pub(super) fn edit(&mut self, edit: impl FnOnce(&mut String, &mut usize) -> bool) -> bool {
        let Some((note, writing)) = self.writing_mut() else {
            return false;
        };
        let left_place = writing.place.take().is_some();
        edit(&mut note.text, &mut writing.cursor) || left_place
    }

    pub(super) fn select_place(&mut self, place: Option<usize>) -> bool {
        let Some((note, writing)) = self.writing_mut() else {
            return false;
        };
        let place = place.filter(|place| *place < note.places.len());
        std::mem::replace(&mut writing.place, place) != place
    }

    /// 去掉批注栏里的一个位置，后面的编号往前补。
    pub(super) fn remove_writing_place(&mut self, index: usize) -> bool {
        let Some(writing) = self.writing else {
            return false;
        };
        self.remove_place(writing.id, index)
    }

    /// 去掉一条批注的某个位置；意见里提到后面那些位置的编号跟着改。
    pub(super) fn remove_place(&mut self, id: NoteId, index: usize) -> bool {
        let Some(note) = self.notes.iter_mut().find(|note| note.id == id) else {
            return false;
        };
        if index >= note.places.len() {
            return false;
        }
        let count = note.places.len();
        note.places.remove(index);
        let mut unused = 0;
        let writing = self.writing.as_mut().filter(|writing| writing.id == id);
        match writing {
            Some(writing) => {
                renumber(&mut note.text, &mut writing.cursor, index, count);
                let last = note.places.len().checked_sub(1);
                writing.place = writing.place.and_then(|place| Some(place.min(last?)));
            }
            None => {
                renumber(&mut note.text, &mut unused, index, count);
                note.is_draft |= !note.is_complete();
            }
        }
        self.update_list();
        true
    }

    /// 删掉一条批注，写到一半的也算。
    pub(super) fn delete(&mut self, id: NoteId) -> bool {
        let count = self.notes.len();
        self.notes.retain(|note| note.id != id);
        self.writing.take_if(|writing| writing.id == id);
        self.update_list();
        self.notes.len() != count
    }

    pub(super) fn clear(&mut self) -> bool {
        self.writing = None;
        self.seen.clear();
        let had_notes = !std::mem::take(&mut self.notes).is_empty();
        self.update_list();
        had_notes
    }

    /// 有批注要跟着走的文件。
    pub fn followed(&self) -> impl Iterator<Item = &Path> {
        self.seen.keys().map(PathBuf::as_path)
    }

    /// 文件现在的正文是 `text`，让批注跟着代码走。返回有没有变化。
    pub fn follow(&mut self, path: &Path, text: &Rope) -> bool {
        let Some(seen) = self.seen.get_mut(path) else {
            return false;
        };
        if seen.is_instance(text) {
            return false;
        }
        let before = std::mem::replace(seen, text.clone());
        let places = self.notes.iter_mut().flat_map(|note| &mut note.places);
        let places = places.filter(|place| place.side == Side::Now && place.path == path);
        let mut places = places.peekable();
        if places.peek().is_none() {
            drop(places);
            self.seen.remove(path);
            return false;
        }
        let hunks = diff_edited(&before, text);
        let mut changed = false;
        for place in places {
            let (rows, was_changed) = (place.rows.clone(), place.is_changed);
            place.follow(text, &hunks);
            changed |= rows != place.rows || was_changed != place.is_changed;
        }
        changed
    }

    /// 文件或文件夹改了名，批注跟过去。
    pub(super) fn rename(&mut self, from: &Path, to: &Path) {
        let renamed = |path: &Path| {
            let rest = path.strip_prefix(from).ok()?;
            // 接上空路径会多出一个斜杠。
            Some(match rest.as_os_str().is_empty() {
                true => to.to_path_buf(),
                false => to.join(rest),
            })
        };
        let places = self.notes.iter_mut().flat_map(|note| &mut note.places);
        for place in places.filter(|place| place.side == Side::Now) {
            if let Some(path) = renamed(&place.path) {
                place.path = path;
            }
        }
        let seen = std::mem::take(&mut self.seen).into_iter();
        let seen = seen.map(|(path, text)| (renamed(&path).unwrap_or(path), text));
        self.seen = seen.collect();
    }

    fn update_list(&mut self) {
        let rows = self.notes.iter().flat_map(|note| {
            let places = match note.places.len() {
                0 | 1 => 0,
                count => count,
            };
            let row = move |place| NoteRow { id: note.id, place };
            std::iter::once(row(None)).chain((0..places).map(move |place| row(Some(place))))
        });
        let rows = rows.collect();
        self.list.set_items(rows);
    }
}

/// 在光标处插入 `words`，和前后的字隔开一格。
fn insert_words(text: &mut String, cursor: &mut usize, words: &str) {
    let (before, after) = text.split_at(*cursor);
    let lead = match before.is_empty() || before.ends_with(char::is_whitespace) {
        true => "",
        false => " ",
    };
    let trail = match after.starts_with(char::is_whitespace) {
        true => "",
        false => " ",
    };
    text_input::insert(text, cursor, &format!("{lead}{words}{trail}"));
}

/// 一共 `count` 个位置，去掉了第 `removed` 个：意见里提到它的地方删掉，后面的编号减一。
/// `list[2]` 这样的下标不是编号，不动。
fn renumber(text: &mut String, cursor: &mut usize, removed: usize, count: usize) {
    let mut result = String::with_capacity(text.len());
    let mut moved_cursor = *cursor;
    let mut rest = 0;
    for (at, _) in text.match_indices('[') {
        let is_index = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ']' | ')');
        if at < rest || text[..at].ends_with(is_index) {
            continue;
        }
        let Some(len) = text[at + 1..].find(']') else {
            break;
        };
        let end = at + len + 2;
        let number = text[at + 1..end - 1].parse::<usize>().ok();
        let Some(index) = number.and_then(|number| number.checked_sub(1)) else {
            continue;
        };
        if index < removed || index >= count {
            continue;
        }
        result.push_str(&text[rest..at]);
        if index > removed {
            result.push_str(&format!("[{index}]"));
        } else if text[end..].starts_with(' ') && (at == 0 || text[..at].ends_with(' ')) {
            // 前后都有空格时只留一个。
            rest = end + 1;
        }
        rest = rest.max(end);
        if *cursor >= rest {
            moved_cursor = result.len() + (*cursor - rest);
        } else if *cursor > at {
            moved_cursor = result.len();
        }
    }
    result.push_str(&text[rest..]);
    *cursor = moved_cursor.min(result.len());
    *text = result;
}

#[cfg(test)]
#[path = "../../../tests/unit/kernel/notes.rs"]
mod tests;
