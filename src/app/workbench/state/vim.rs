//! vim 模式在按键这一层记着的：按了一半的命令，和录下来的按键。

use crate::core::event::{KeyCode, KeyEvent};
use crate::kernel::vim::VimKeys;
use rustc_hash::FxHashMap;
use std::rc::Rc;

/// 宏里的一步。
#[derive(Debug, Clone)]
pub(in crate::app::workbench) enum Step {
    Key(KeyEvent),
    /// 选用了一条补全：去掉光标前的 `back` 个字，换成 `before`，光标后面接上 `after`。
    /// 重放时列表里不一定还有它，所以记结果，不记按键。
    Completed {
        back: usize,
        before: String,
        after: String,
    },
    Pasted(String),
}

/// 正在重放的一个宏。
#[derive(Debug)]
struct Playing {
    steps: Rc<[Step]>,
    next: usize,
    /// 连这一遍在内还要放几遍。
    times: usize,
}

#[derive(Debug, Default)]
pub(in crate::app::workbench) struct VimInput {
    pub keys: VimKeys,
    recording: Option<(char, Vec<Step>)>,
    macros: FxHashMap<char, Rc<[Step]>>,
    /// `@@` 重放它。
    last_played: Option<char>,
    /// 宏里可以再放别的宏，最后一个是正在放的。
    playing: Vec<Playing>,
}

impl VimInput {
    /// 正在录到哪个寄存器。
    pub fn recording(&self) -> Option<char> {
        self.recording.as_ref().map(|(name, _)| *name)
    }

    pub fn is_playing(&self) -> bool {
        !self.playing.is_empty()
    }

    pub fn record(&mut self, step: Step) {
        if let Some((_, steps)) = self.recording.as_mut().filter(|_| self.playing.is_empty()) {
            steps.push(step);
        }
    }

    /// 刚才那个键是给补全列表的，不录。
    pub fn forget_last_step(&mut self) {
        if let Some((_, steps)) = self.recording.as_mut().filter(|_| self.playing.is_empty()) {
            steps.pop();
        }
    }

    pub fn start_recording(&mut self, name: char) {
        self.recording = Some((name, Vec::new()));
        self.keys.is_recording = true;
    }

    /// 录完了。大写字母接在原来的后面。
    pub fn stop_recording(&mut self) {
        self.keys.is_recording = false;
        let Some((name, mut steps)) = self.recording.take() else {
            return;
        };
        // 最后那个 `q` 是用来停下的。
        steps.pop();
        let key = name.to_ascii_lowercase();
        if name.is_ascii_uppercase() {
            let before = self.macros.get(&key).map_or(&[][..], |steps| steps);
            steps.splice(..0, before.iter().cloned());
        }
        self.macros.insert(key, steps.into());
    }

    /// 开始重放；没有录过就把 `text` 当作按键。`@@` 是上次那个。
    pub fn play(&mut self, name: char, times: usize, text: impl FnOnce(char) -> Option<String>) {
        let name = match name {
            '@' => self.last_played,
            name => Some(name.to_ascii_lowercase()),
        };
        let Some(name) = name else {
            return;
        };
        self.last_played = Some(name);
        let recorded = self.macros.get(&name).cloned();
        let Some(steps) = recorded.or_else(|| Some(text(name)?.chars().map(typed).collect()))
        else {
            return;
        };
        // 最后一步是放宏自己时不必再回来，免得越叠越深。
        let is_done = |playing: &Playing| playing.next == playing.steps.len() && playing.times == 1;
        while self.playing.last().is_some_and(is_done) {
            self.playing.pop();
        }
        if !steps.is_empty() {
            self.playing.push(Playing {
                steps,
                next: 0,
                times,
            });
        }
    }

    pub fn stop_playing(&mut self) {
        self.playing.clear();
        self.keys.cancel();
    }

    pub fn next_step(&mut self) -> Option<Step> {
        loop {
            let playing = self.playing.last_mut()?;
            if let Some(step) = playing.steps.get(playing.next) {
                playing.next += 1;
                return Some(step.clone());
            }
            playing.times -= 1;
            playing.next = 0;
            if playing.times == 0 {
                self.playing.pop();
            }
        }
    }
}

/// 打出 `ch` 要按的键。
fn typed(ch: char) -> Step {
    let code = match ch {
        '\n' | '\r' => KeyCode::Enter,
        '\t' => KeyCode::Tab,
        '\u{1b}' => KeyCode::Esc,
        '\u{8}' => KeyCode::Backspace,
        ch => KeyCode::Char(ch),
    };
    Step::Key(KeyEvent::press(code))
}

#[cfg(test)]
#[path = "../../../../tests/unit/app/workbench/state/vim.rs"]
mod tests;
