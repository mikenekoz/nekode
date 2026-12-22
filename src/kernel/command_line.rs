//! 底部的 `:` 命令行：可以执行的命令，以及按输入筛选它们。

use super::ex;
use crate::core::fuzzy::fuzzy_match;
use crate::core::{text_input, Command};
use crate::kernel::services::ports::DirEntryInfo;

/// 一个文件夹里最多列这么多。
const MAX_PATHS: usize = 200;

/// 名称、vim 风格的缩写（没有就是空的）和命令。没有输入时按这个顺序列出。
static COMMANDS: &[(&str, &str, Command)] = &[
    ("File: Open...", "e", Command::OpenFile),
    ("File: Save", "w", Command::Save),
    ("File: Save and Quit", "wq", Command::SaveAndQuit),
    ("File: Close Tab", "bd", Command::CloseTab),
    ("File: Reload from Disk", "", Command::ReloadFromDisk),
    ("Go: Back", "", Command::JumpBack),
    ("Go: Forward", "", Command::JumpForward),
    ("Go: Next Problem", "", Command::NextProblem),
    ("Go: Previous Problem", "", Command::PrevProblem),
    ("Go: Next Change", "", Command::NextChange),
    ("Go: Previous Change", "", Command::PrevChange),
    ("Go: Next Tab", "bn", Command::NextTab),
    ("Go: Previous Tab", "bp", Command::PrevTab),
    ("Edit: Find", "", Command::Find),
    ("Edit: Replace", "", Command::Replace),
    ("Edit: Toggle Comment", "", Command::TOGGLE_COMMENT),
    ("Edit: Copy with Location", "", Command::CopyWithLocation),
    ("Edit: Move Line Up", "", Command::MoveLineUp),
    ("Edit: Move Line Down", "", Command::MoveLineDown),
    ("Edit: Duplicate Line Up", "", Command::DuplicateLineUp),
    ("Edit: Duplicate Line Down", "", Command::DuplicateLineDown),
    ("Edit: Delete Line", "", Command::DELETE_LINE),
    ("Editor: Fold", "", Command::EditorFold),
    ("Editor: Unfold", "", Command::EditorUnfold),
    ("Editor: Add Cursor Above", "", Command::AddCursorAbove),
    ("Editor: Add Cursor Below", "", Command::AddCursorBelow),
    (
        "Editor: Add Cursor at Next Match",
        "",
        Command::AddCursorAtNextMatch,
    ),
    (
        "Editor: Add Cursor at All Matches",
        "",
        Command::AddCursorAtAllMatches,
    ),
    (
        "Editor: Remove Secondary Cursors",
        "",
        Command::RemoveSecondaryCursors,
    ),
    ("Changes: Review All", "", Command::ReviewChanges),
    ("Notes: Cite Code", "", Command::AddNote),
    ("Notes: Show All", "", Command::ShowNotes),
    ("Notes: Copy All", "", Command::CopyNotes),
    ("Changes: Show or Hide Old Code", "", Command::ToggleChange),
    (
        "Changes: Revert Change at Cursor",
        "",
        Command::RevertChange,
    ),
    ("View: Toggle Sidebar", "", Command::ToggleSidebar),
    ("View: Toggle Outline", "", Command::ToggleOutline),
    ("View: Toggle Minimap", "", Command::ToggleMinimap),
    ("View: Focus Explorer", "", Command::FocusExplorer),
    ("View: Focus Search", "", Command::FocusSearch),
    ("View: Focus Editor", "", Command::FocusEditor),
    ("View: Diagnostics", "", Command::OpenDiagnostics),
    ("LSP: Hover", "", Command::LspHover),
    ("LSP: Go to Definition", "", Command::LspDefinition),
    ("LSP: Find References", "", Command::LspReferences),
    ("LSP: Rename Symbol", "", Command::LspRename),
    ("LSP: Code Action", "", Command::LspCodeAction),
    ("LSP: Document Symbols", "", Command::LspDocumentSymbols),
    ("LSP: Workspace Symbols", "", Command::LspWorkspaceSymbols),
    ("LSP: Format Document", "", Command::LspFormat),
    ("LSP: Format Selection", "", Command::LspFormatSelection),
    ("LSP: Completion", "", Command::LspCompletion),
    ("LSP: Signature Help", "", Command::LspSignatureHelp),
    ("Explorer: New File", "", Command::ExplorerNewFile),
    ("Explorer: New Folder", "", Command::ExplorerNewFolder),
    ("Explorer: Rename", "", Command::ExplorerRename),
    ("Explorer: Delete", "", Command::ExplorerDelete),
    ("Explorer: Cut", "", Command::ExplorerCut),
    ("Explorer: Copy", "", Command::ExplorerCopy),
    ("Explorer: Paste", "", Command::ExplorerPaste),
    (
        "Preferences: Open Settings (JSON)",
        "",
        Command::OpenSettings,
    ),
    ("Settings: Reload", "", Command::ReloadSettings),
    ("App: Hard Reload", "", Command::HardReload),
    ("Quit", "q", Command::Quit),
];

/// 选中一条候选之后做什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Run(Command),
    /// 执行输入的这一行，它已经是写全的 vim 命令。
    Typed,
    /// 把输入补成这样。
    Fill(String),
}

/// 命令行里的一条候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandMatch {
    pub label: String,
    /// vim 里叫什么；没有就是空的。
    pub alias: &'static str,
    pub choice: Choice,
    /// 名称里匹配上的字符的字节位置。
    pub positions: Vec<usize>,
}

/// 一个文件夹里有什么，用来补全路径。
#[derive(Debug, Clone)]
struct Folder {
    /// 输入里写的那一段，以 `/` 结尾，或者是空的。
    typed: String,
    entries: Vec<DirEntryInfo>,
}

/// `input` 是 `:` 之后键入的内容。
///
/// 有两种用法：F1 打开的是命令列表，输入什么就筛出什么，回车执行选中的那条；vim 的 `:`
/// 回车执行输入的内容，候选只是提示，按 Tab 才会选中。
#[derive(Debug, Clone, Default)]
pub struct CommandLineState {
    pub active: bool,
    pub is_vim: bool,
    pub input: String,
    /// 光标在第几个字节。
    pub cursor: usize,
    pub matches: Vec<CommandMatch>,
    pub selected: Option<usize>,
    /// 用户自己打的内容；补全和翻历史时 `input` 会换成别的。
    typed: String,
    /// 正在看第几条历史。
    recalled: Option<usize>,
    folder: Option<Folder>,
}

impl CommandLineState {
    pub fn open() -> Self {
        let mut line = Self {
            active: true,
            ..Self::default()
        };
        line.refresh();
        line
    }

    /// vim 的 `:`，先填好 `input`。
    pub fn open_vim(input: String) -> Self {
        let mut line = Self {
            active: true,
            is_vim: true,
            cursor: input.len(),
            input,
            ..Self::default()
        };
        line.refresh();
        line
    }

    /// 列出所有的 vim 命令。
    pub fn open_help() -> Self {
        Self {
            matches: vim_names(""),
            ..Self::open_vim(String::new())
        }
    }

    pub fn insert(&mut self, ch: char) {
        text_input::insert(
            &mut self.input,
            &mut self.cursor,
            ch.encode_utf8(&mut [0; 4]),
        );
        self.refresh();
    }

    /// 已经没有内容可删时返回 `false`。
    pub fn backspace(&mut self) -> bool {
        let was_empty = self.input.is_empty();
        text_input::backspace(&mut self.input, &mut self.cursor);
        self.refresh();
        !was_empty
    }

    pub fn delete_forward(&mut self) -> bool {
        let deleted = text_input::delete(&mut self.input, self.cursor);
        self.refresh();
        deleted
    }

    /// 删掉光标前面的全部内容。
    pub fn delete_to_start(&mut self) -> bool {
        let deleted = self.input.drain(..self.cursor).count() > 0;
        self.cursor = 0;
        self.refresh();
        deleted
    }

    pub fn move_left(&mut self) -> bool {
        text_input::move_left(&self.input, &mut self.cursor)
    }

    pub fn move_right(&mut self) -> bool {
        text_input::move_right(&self.input, &mut self.cursor)
    }

    pub fn move_to_start(&mut self) -> bool {
        text_input::move_to(&mut self.cursor, 0)
    }

    pub fn move_to_end(&mut self) -> bool {
        text_input::move_to(&mut self.cursor, self.input.len())
    }

    /// 换掉整行；打过的内容不动，还能翻回来。
    fn show(&mut self, input: String) {
        self.cursor = input.len();
        self.input = input;
    }

    fn refresh(&mut self) {
        self.typed.clone_from(&self.input);
        self.recalled = None;
        self.matches = self.find_matches();
        self.selected = (!self.is_vim && !self.matches.is_empty()).then_some(0);
    }

    /// 到头后绕回另一端。
    pub fn move_selection(&mut self, delta: isize) -> bool {
        let count = self.matches.len() as isize;
        if count == 0 {
            return false;
        }
        let next = match self.selected {
            Some(selected) => (selected as isize + delta).rem_euclid(count),
            None if delta > 0 => 0,
            None => count - 1,
        };
        self.selected.replace(next as usize) != Some(next as usize)
    }

    /// Tab：换到下一条候选，能填的就填进输入里。只有一条时补完接着往下找。
    pub fn complete(&mut self, delta: isize) -> bool {
        let is_filled = |line: &Self| match line.chosen() {
            Some(Choice::Fill(text)) => Some(*text == line.input),
            _ => None,
        };
        let changed = is_filled(self) != Some(false) && self.move_selection(delta);
        // 正好轮到已经写好的内容，再往下换一条。
        if is_filled(self) == Some(true) {
            self.move_selection(delta);
        }
        let next = match self.chosen() {
            Some(Choice::Fill(text)) => text.clone(),
            _ => self.typed.clone(),
        };
        if next == self.input {
            return changed;
        }
        self.show(next);
        let fills = self
            .matches
            .iter()
            .filter(|found| matches!(found.choice, Choice::Fill(_)));
        if fills.count() == 1 {
            self.refresh();
        }
        true
    }

    pub fn chosen(&self) -> Option<&Choice> {
        Some(&self.matches.get(self.selected?)?.choice)
    }

    /// 选中的是一个文件夹：填进来接着选，而不是执行。返回是不是这样。
    pub fn enter_folder(&mut self) -> bool {
        let Some(Choice::Fill(text)) = self.chosen().cloned() else {
            return false;
        };
        if !text.ends_with('/') || text == self.input {
            return false;
        }
        self.show(text);
        self.refresh();
        true
    }

    /// 翻以前执行过的命令，只看开头和打的字一样的。`history` 从旧到新。
    pub fn recall(&mut self, history: &[String], older: bool) -> bool {
        let fits = |index: &usize| history[*index].starts_with(&self.typed);
        let from = self.recalled.unwrap_or(history.len());
        let next = match older {
            true => (0..from).rev().find(fits),
            false => (from + 1..history.len()).find(fits),
        };
        if next.is_none() && (older || self.recalled.is_none()) {
            return false;
        }
        self.recalled = next;
        self.show(next.map_or(&self.typed, |index| &history[index]).clone());
        self.matches.clear();
        self.selected = None;
        true
    }

    /// 正在输入的路径在哪个文件夹里；不在输入路径时没有。
    pub fn folder_being_typed(&self) -> Option<&str> {
        let path = &self.typed[path_start(&self.typed)?..];
        Some(&path[..path.rfind('/').map_or(0, |slash| slash + 1)])
    }

    /// `typed` 里有这些东西。用户已经往下写了就不管它。
    pub fn set_folder(&mut self, typed: String, entries: Vec<DirEntryInfo>) -> bool {
        if self.folder_being_typed() != Some(typed.as_str()) {
            return false;
        }
        self.folder = Some(Folder { typed, entries });
        if self.input == self.typed {
            self.refresh();
        }
        true
    }

    pub fn needs_folder(&self) -> bool {
        let wanted = self.folder_being_typed();
        let has = self.folder.as_ref().map(|folder| folder.typed.as_str());
        wanted.is_some() && wanted != has
    }

    fn find_matches(&self) -> Vec<CommandMatch> {
        let input = self.input.trim_start();
        let typed = |label: String| CommandMatch {
            label,
            alias: "",
            choice: Choice::Typed,
            positions: Vec::new(),
        };
        let parsed = ex::parse(input).ok();
        let paths = path_start(&self.input).map(|start| self.paths(start));
        if let Some(found) = paths.or_else(|| setting_names(&self.input)) {
            let label = parsed.filter(|_| !self.is_vim).map(|line| line[0].label);
            let run = label.map(|label| typed(label.to_string()));
            return run.into_iter().chain(found).collect();
        }
        if self.is_vim {
            if input.is_empty()
                || !input
                    .chars()
                    .all(|ch| ch.is_ascii_alphabetic() || ch == ' ')
            {
                return Vec::new();
            }
            let mut found = vim_names(input);
            if input.len() > 1 {
                let others = matching_commands(input).into_iter();
                found.extend(others.filter(|found| found.alias.is_empty()));
            }
            return found;
        }

        let mut found = matching_commands(input);
        let is_listed = found.first().is_some_and(|found| found.alias == input);
        if let Some(line) = parsed.filter(|_| !is_listed && parse_position(input.trim()).is_none())
        {
            // 只打了一个词时多半是在找命令，别让回车改了正文。
            let is_word = input.chars().all(|ch| ch.is_ascii_alphabetic());
            let is_safe = !is_word || !line.iter().any(|line| line.command.changes_text());
            let at = if is_safe { 0 } else { found.len() };
            found.insert(at, typed(line[0].label.to_string()));
        }
        found
    }

    /// 文件夹里名字对得上的，文件夹在前。
    fn paths(&self, start: usize) -> Vec<CommandMatch> {
        let (command, path) = self.input.split_at(start);
        let Some(folder) = self.folder.as_ref().filter(|f| path.starts_with(&f.typed)) else {
            return Vec::new();
        };
        let begun = path[folder.typed.len()..]
            .replace("\\ ", " ")
            .to_lowercase();
        let fits = |entry: &&DirEntryInfo| {
            let name = entry.name.to_lowercase();
            name.starts_with(&begun) && (begun.starts_with('.') || !name.starts_with('.'))
        };
        let mut found: Vec<_> = folder.entries.iter().filter(fits).collect();
        found.sort_by_key(|entry| (!entry.is_dir, entry.name.to_lowercase()));
        let found = found.into_iter().take(MAX_PATHS).map(|entry| {
            let slash = if entry.is_dir { "/" } else { "" };
            let label = format!("{}{slash}", entry.name);
            let escaped = label.replace(' ', "\\ ");
            CommandMatch {
                label,
                alias: "",
                choice: Choice::Fill(format!("{command}{}{escaped}", folder.typed)),
                positions: Vec::new(),
            }
        });
        found.collect()
    }
}

/// `:e ` 和 `:w ` 后面的路径从第几个字节开始。
fn path_start(input: &str) -> Option<usize> {
    let command = input.trim_start_matches([' ', ':']);
    let word = command.find(|ch: char| !ch.is_ascii_alphabetic())?;
    ex::find_name(&command[..word]).filter(|name| name.takes_path)?;
    let rest = &command[word..];
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    let path = rest.trim_start_matches(' ');
    (path.len() < rest.len()).then(|| input.len() - path.len())
}

/// `:set ` 后面能写什么。
fn setting_names(input: &str) -> Option<Vec<CommandMatch>> {
    let (command, begun) = input.rsplit_once(' ')?;
    let word = command.split(' ').next()?;
    ex::find_name(word).filter(|name| name.short == "se")?;
    let settings = SETTINGS.iter().filter(|(name, _)| name.starts_with(begun));
    let settings = settings.map(|(name, label)| CommandMatch {
        label: label.to_string(),
        alias: name,
        choice: Choice::Fill(format!("{command} {name}")),
        positions: Vec::new(),
    });
    Some(settings.collect())
}

/// `:set` 认得的，和给用户看的说明。
const SETTINGS: &[(&str, &str)] = &[
    ("nu", "Show line numbers"),
    ("nonu", "Hide line numbers"),
    ("rnu", "Count line numbers from the cursor"),
    ("nornu", "Count line numbers from the top"),
    ("ic", "Ignore case when searching"),
    ("noic", "Match case when searching"),
    ("ts=", "Width of a tab, for example ts=4"),
];

/// 能写成 `begun` 开头的 vim 命令。说明一样的只留第一个。
fn vim_names(begun: &str) -> Vec<CommandMatch> {
    let mut found: Vec<CommandMatch> = Vec::new();
    for name in ex::NAMES.iter().filter(|name| name.begins_with(begun)) {
        if found.iter().all(|found| found.label != name.label) {
            found.push(CommandMatch {
                label: name.label.to_string(),
                alias: name.short,
                choice: Choice::Fill(name.short.to_string()),
                positions: Vec::new(),
            });
        }
    }
    // 正好写的就是它的排在前面。
    found.sort_by_key(|found| found.alias != begun);
    found
}

fn matching_commands(input: &str) -> Vec<CommandMatch> {
    let input = input.trim();
    if let Some((line, column)) = parse_position(input) {
        return vec![CommandMatch {
            label: format!("Go to line {line}"),
            alias: "",
            choice: Choice::Run(Command::GoToLine { line, column }),
            positions: Vec::new(),
        }];
    }
    let mut found: Vec<(i32, CommandMatch)> = COMMANDS
        .iter()
        .filter_map(|(label, alias, command)| {
            let is_alias = !alias.is_empty() && *alias == input;
            let matched = fuzzy_match(input, label);
            let matched = matched.or_else(|| is_alias.then(Default::default))?;
            let score = if is_alias { i32::MAX } else { matched.score };
            let command = CommandMatch {
                label: label.to_string(),
                alias,
                choice: Choice::Run(command.clone()),
                positions: matched.positions,
            };
            Some((score, command))
        })
        .collect();
    // 排序是稳定的，分数相同时保持表里的顺序。
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, command)| command).collect()
}

/// `42` 或 `42:7`，都从 1 数起。
pub(in crate::kernel) fn parse_position(text: &str) -> Option<(usize, Option<usize>)> {
    let (line, column) = text.split_once(':').unwrap_or((text, ""));
    let column = (!column.is_empty()).then(|| column.parse());
    Some((line.parse().ok()?, column.transpose().ok()?))
}

#[cfg(test)]
#[path = "../../tests/unit/kernel/command_line.rs"]
mod tests;
