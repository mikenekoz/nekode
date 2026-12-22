//! 跳转前后的位置，供后退和前进。

use super::state::renamed_path;
use std::path::{Path, PathBuf};

const MAX_PLACES: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

impl Place {
    fn is_same_line(&self, other: &Self) -> bool {
        self.path == other.path && self.line == other.line
    }
}

#[derive(Debug, Default)]
pub struct JumpHistory {
    back: Vec<Place>,
    forward: Vec<Place>,
}

impl JumpHistory {
    /// 从 `from` 跳走之前调用。
    pub fn leave(&mut self, from: Place) {
        self.forward.clear();
        push(&mut self.back, from);
    }

    /// 文件或文件夹从 `from` 改名成了 `to`。
    pub fn rename(&mut self, from: &Path, to: &Path) {
        for place in self.back.iter_mut().chain(&mut self.forward) {
            if let Some(path) = renamed_path(&place.path, from, to) {
                place.path = path;
            }
        }
    }

    /// 后退（`backward`）或前进一步，返回要去的位置。`here` 是现在的位置，记下来以便再回来。
    pub fn step(&mut self, backward: bool, here: Option<Place>) -> Option<Place> {
        let (from, to) = if backward {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        let mut target = from.pop()?;
        // 已经在那一行了，再走一步。
        while here.as_ref().is_some_and(|here| here.is_same_line(&target)) {
            target = from.pop()?;
        }
        if let Some(here) = here {
            push(to, here);
        }
        Some(target)
    }
}

fn push(places: &mut Vec<Place>, place: Place) {
    places.pop_if(|last| last.is_same_line(&place));
    places.push(place);
    if places.len() > MAX_PLACES {
        places.remove(0);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/jumps.rs"]
mod tests;
