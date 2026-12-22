//! 底部的 `:` 命令行：可以执行的命令，以及按输入筛选它们。

use crate::core::fuzzy::fuzzy_match;
use crate::core::Command;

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
    ("Edit: Toggle Comment", "", Command::ToggleComment),
    ("Edit: Copy with Location", "", Command::CopyWithLocation),
    ("Edit: Move Line Up", "", Command::MoveLineUp),
    ("Edit: Move Line Down", "", Command::MoveLineDown),
    ("Edit: Duplicate Line Up", "", Command::DuplicateLineUp),
    ("Edit: Duplicate Line Down", "", Command::DuplicateLineDown),
    ("Edit: Delete Line", "", Command::DeleteLine),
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

/// 命令行里的一条候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandMatch {
    pub label: String,
    pub alias: &'static str,
    pub command: Command,
    /// 名称里匹配上的字符的字节位置。
    pub positions: Vec<usize>,
}

/// `input` 是 `:` 之后键入的内容；只能在末尾增删。
#[derive(Debug, Clone, Default)]
pub struct CommandLineState {
    pub active: bool,
    pub input: String,
    pub matches: Vec<CommandMatch>,
    pub selected: usize,
}

impl CommandLineState {
    pub fn open() -> Self {
        Self {
            active: true,
            matches: matching_commands(""),
            ..Self::default()
        }
    }

    pub fn insert(&mut self, ch: char) {
        self.input.push(ch);
        self.refresh();
    }

    /// 已经没有内容可删时返回 `false`。
    pub fn backspace(&mut self) -> bool {
        let deleted = self.input.pop().is_some();
        self.refresh();
        deleted
    }

    fn refresh(&mut self) {
        self.matches = matching_commands(&self.input);
        self.selected = 0;
    }

    /// 到头后绕回另一端。
    pub fn move_selection(&mut self, delta: isize) -> bool {
        let count = self.matches.len();
        if count == 0 {
            return false;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        std::mem::replace(&mut self.selected, next) != next
    }
}

fn matching_commands(input: &str) -> Vec<CommandMatch> {
    let input = input.trim();
    if let Some((line, column)) = parse_position(input) {
        return vec![CommandMatch {
            label: format!("Go to line {line}"),
            alias: "",
            command: Command::GoToLine { line, column },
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
                command: command.clone(),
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
