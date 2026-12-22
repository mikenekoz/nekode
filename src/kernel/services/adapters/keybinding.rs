//! 快捷键：按键 → 命令（支持上下文）

use crate::core::edit::Motion;
use crate::core::event::Key;
use crate::core::event::{KeyCode, KeyModifiers};
use crate::core::vim::VimCommand;
use crate::core::Command;
use crate::core::Service;
use rustc_hash::FxHashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeybindingContext {
    Global,
    Editor,
    EditorSearchBar,
    SidebarExplorer,
    CommandLine,
    Overlay,
    /// 编辑区里，vim 的普通模式和可视模式。
    Vim,
}

impl KeybindingContext {
    pub fn parse(value: &str) -> Option<Self> {
        let v = value.trim().to_ascii_lowercase();
        match v.as_str() {
            "global" => Some(Self::Global),
            "editor" => Some(Self::Editor),
            "searchbar" | "editorsearchbar" | "editor.searchbar" => Some(Self::EditorSearchBar),
            "explorer" | "sidebarexplorer" | "sidebar.explorer" => Some(Self::SidebarExplorer),
            "commandline" | "command_line" | "cmdline" => Some(Self::CommandLine),
            "overlay" => Some(Self::Overlay),
            "vim" => Some(Self::Vim),
            _ => None,
        }
    }
}

pub struct KeybindingService {
    global: FxHashMap<Key, Command>,
    editor: FxHashMap<Key, Command>,
    editor_search_bar: FxHashMap<Key, Command>,
    sidebar_explorer: FxHashMap<Key, Command>,
    command_line: FxHashMap<Key, Command>,
    overlay: FxHashMap<Key, Command>,
    vim: FxHashMap<Key, Command>,
}

impl KeybindingService {
    pub fn new() -> Self {
        Self::with_defaults()
    }

    pub fn with_defaults() -> Self {
        Self {
            global: default_global_keybindings(),
            editor: default_editor_keybindings(),
            editor_search_bar: default_editor_search_bar_keybindings(),
            sidebar_explorer: default_sidebar_explorer_keybindings(),
            command_line: default_command_line_keybindings(),
            overlay: default_overlay_keybindings(),
            vim: default_vim_keybindings(),
        }
    }

    /// 查找按键对应的命令。没有绑定时再按传统终端编码下的等价键查一次，见
    /// [`legacy_equivalent`]。
    pub fn resolve(&self, context: KeybindingContext, key: &Key) -> Option<&Command> {
        self.lookup(context, key)
            .or_else(|| self.lookup(context, &legacy_equivalent(key)?))
    }

    /// vim 看到的是哪个键：`Shift+Enter`、`Ctrl+M` 没有别的用处时就是回车。
    pub fn as_vim_key(&self, key: Key) -> Key {
        match self.lookup(KeybindingContext::Editor, &key.normalized()) {
            Some(_) => key,
            None => legacy_equivalent(&key).unwrap_or(key),
        }
    }

    fn lookup(&self, context: KeybindingContext, key: &Key) -> Option<&Command> {
        match context {
            KeybindingContext::Global => self.global.get(key),
            KeybindingContext::Editor => self.editor.get(key).or_else(|| self.global.get(key)),
            KeybindingContext::EditorSearchBar => self
                .editor_search_bar
                .get(key)
                .or_else(|| self.editor.get(key))
                .or_else(|| self.global.get(key)),
            KeybindingContext::SidebarExplorer => self
                .sidebar_explorer
                .get(key)
                .or_else(|| self.global.get(key)),
            KeybindingContext::CommandLine => {
                self.command_line.get(key).or_else(|| self.global.get(key))
            }
            KeybindingContext::Overlay => self.overlay.get(key).or_else(|| self.global.get(key)),
            KeybindingContext::Vim => self.vim.get(key),
        }
    }

    pub fn bindings(&self, context: KeybindingContext) -> &FxHashMap<Key, Command> {
        match context {
            KeybindingContext::Global => &self.global,
            KeybindingContext::Editor => &self.editor,
            KeybindingContext::EditorSearchBar => &self.editor_search_bar,
            KeybindingContext::SidebarExplorer => &self.sidebar_explorer,
            KeybindingContext::CommandLine => &self.command_line,
            KeybindingContext::Overlay => &self.overlay,
            KeybindingContext::Vim => &self.vim,
        }
    }

    /// 触发 `command` 的按键，供界面提示。同一命令绑了多个键时取修饰键最少的。
    pub fn key_for(&self, command: &Command) -> Option<Key> {
        [KeybindingContext::Global, KeybindingContext::Editor]
            .into_iter()
            .flat_map(|context| self.bindings(context))
            .filter(|(_, bound)| *bound == command)
            .map(|(key, _)| (key, key.to_string()))
            .min_by(|(_, a), (_, b)| {
                let modifiers = |label: &str| label.matches('+').count();
                modifiers(a).cmp(&modifiers(b)).then_with(|| a.cmp(b))
            })
            .map(|(key, _)| *key)
    }

    pub fn bind(&mut self, context: KeybindingContext, key: Key, command: Command) {
        self.map_mut(context).insert(key, command);
    }

    pub fn unbind(&mut self, context: KeybindingContext, key: &Key) -> Option<Command> {
        self.map_mut(context).remove(key)
    }

    fn map_mut(&mut self, context: KeybindingContext) -> &mut FxHashMap<Key, Command> {
        match context {
            KeybindingContext::Global => &mut self.global,
            KeybindingContext::Editor => &mut self.editor,
            KeybindingContext::EditorSearchBar => &mut self.editor_search_bar,
            KeybindingContext::SidebarExplorer => &mut self.sidebar_explorer,
            KeybindingContext::CommandLine => &mut self.command_line,
            KeybindingContext::Overlay => &mut self.overlay,
            KeybindingContext::Vim => &mut self.vim,
        }
    }
}

/// 传统终端编码里和 `key` 发送同样字节的键。
///
/// 新键盘协议能把它们区分开，但用户的手感来自旧编码：`Shift+Enter` 仍应换行，`Ctrl+[`
/// 仍应等于 Esc。
fn legacy_equivalent(key: &Key) -> Option<Key> {
    let code = match key.code {
        KeyCode::Enter | KeyCode::Backspace | KeyCode::Esc if !key.modifiers.is_empty() => key.code,
        KeyCode::Char('[') if key.modifiers == KeyModifiers::CONTROL => KeyCode::Esc,
        KeyCode::Char('i') if key.modifiers == KeyModifiers::CONTROL => KeyCode::Tab,
        KeyCode::Char('m') if key.modifiers == KeyModifiers::CONTROL => KeyCode::Enter,
        _ => return None,
    };
    Some(Key::simple(code))
}

impl Default for KeybindingService {
    fn default() -> Self {
        Self::new()
    }
}

impl Service for KeybindingService {
    fn name(&self) -> &'static str {
        "KeybindingService"
    }
}

fn default_global_keybindings() -> FxHashMap<Key, Command> {
    let mut bindings = FxHashMap::default();
    bindings.reserve(32);

    bindings.insert(Key::simple(KeyCode::Esc), Command::Escape);

    bindings.insert(Key::ctrl(KeyCode::Char('q')), Command::Quit);
    bindings.insert(Key::ctrl(KeyCode::Char('p')), Command::OpenFile);
    bindings.insert(Key::ctrl(KeyCode::Char('n')), Command::ExplorerNewFile);
    bindings.insert(Key::ctrl(KeyCode::Char('s')), Command::Save);
    bindings.insert(Key::ctrl(KeyCode::Char('w')), Command::CloseTab);
    bindings.insert(Key::ctrl(KeyCode::Tab), Command::NextTab);
    bindings.insert(Key::ctrl_shift(KeyCode::Tab), Command::PrevTab);

    bindings.insert(Key::ctrl(KeyCode::Char('z')), Command::Undo);
    bindings.insert(Key::ctrl(KeyCode::Char('y')), Command::Redo);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('z')), Command::Redo);
    bindings.insert(Key::ctrl(KeyCode::Char('c')), Command::Copy);
    bindings.insert(
        Key::ctrl_shift(KeyCode::Char('c')),
        Command::CopyWithLocation,
    );
    bindings.insert(Key::ctrl(KeyCode::Char('x')), Command::Cut);
    bindings.insert(Key::ctrl(KeyCode::Char('v')), Command::Paste);
    bindings.insert(Key::ctrl(KeyCode::Char('a')), Command::SelectAll);

    bindings.insert(Key::ctrl(KeyCode::Char('f')), Command::Find);
    bindings.insert(Key::ctrl(KeyCode::Char('h')), Command::Replace);
    bindings.insert(Key::simple(KeyCode::F(3)), Command::FindNext);
    bindings.insert(Key::shift(KeyCode::F(3)), Command::FindPrev);
    bindings.insert(Key::ctrl(KeyCode::Char('g')), Command::FindNext);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('g')), Command::FindPrev);

    bindings.insert(Key::simple(KeyCode::F(1)), Command::OpenCommandLine);
    bindings.insert(
        Key::ctrl_shift(KeyCode::Char('p')),
        Command::OpenCommandLine,
    );
    bindings.insert(Key::ctrl(KeyCode::Char('b')), Command::ToggleSidebar);
    // tmux 默认把 Ctrl+B 留给自己，按一次到不了这里。
    bindings.insert(Key::simple(KeyCode::F(9)), Command::ToggleSidebar);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('e')), Command::FocusExplorer);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('f')), Command::FocusSearch);
    bindings.insert(Key::ctrl(KeyCode::Char('j')), Command::OpenDiagnostics);
    bindings.insert(Key::simple(KeyCode::F(8)), Command::NextProblem);
    bindings.insert(Key::shift(KeyCode::F(8)), Command::PrevProblem);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('d')), Command::ReviewChanges);
    bindings.insert(Key::simple(KeyCode::F(4)), Command::AddNote);
    bindings.insert(Key::shift(KeyCode::F(4)), Command::ShowNotes);
    bindings.insert(Key::simple(KeyCode::F(6)), Command::ToggleChange);
    bindings.insert(Key::simple(KeyCode::F(7)), Command::NextChange);
    bindings.insert(Key::shift(KeyCode::F(7)), Command::PrevChange);
    bindings.insert(Key::ctrl(KeyCode::Char(',')), Command::OpenSettings);

    bindings
}

fn default_editor_keybindings() -> FxHashMap<Key, Command> {
    let mut bindings = FxHashMap::default();
    bindings.reserve(48);

    bindings.insert(Key::simple(KeyCode::Left), Command::Move(Motion::Left, 1));
    bindings.insert(Key::simple(KeyCode::Right), Command::Move(Motion::Right, 1));
    bindings.insert(Key::simple(KeyCode::Up), Command::Move(Motion::Up, 1));
    bindings.insert(Key::simple(KeyCode::Down), Command::Move(Motion::Down, 1));
    bindings.insert(
        Key::simple(KeyCode::Home),
        Command::Move(Motion::LineStart, 1),
    );
    bindings.insert(Key::simple(KeyCode::End), Command::Move(Motion::LineEnd, 1));
    bindings.insert(
        Key::ctrl(KeyCode::Home),
        Command::Move(Motion::FileStart, 1),
    );
    bindings.insert(Key::ctrl(KeyCode::End), Command::Move(Motion::FileEnd, 1));
    bindings.insert(Key::ctrl(KeyCode::Left), Command::Move(Motion::WordLeft, 1));
    bindings.insert(
        Key::ctrl(KeyCode::Right),
        Command::Move(Motion::WordRight, 1),
    );

    bindings.insert(Key::simple(KeyCode::Enter), Command::InsertNewline);
    bindings.insert(Key::simple(KeyCode::Tab), Command::InsertTab);
    bindings.insert(Key::simple(KeyCode::BackTab), Command::Outdent);
    bindings.insert(Key::ctrl(KeyCode::Char('/')), Command::TOGGLE_COMMENT);
    // 不支持增强键盘协议的终端把 Ctrl+/ 发成 Ctrl+7。
    bindings.insert(Key::ctrl(KeyCode::Char('7')), Command::TOGGLE_COMMENT);
    bindings.insert(Key::alt(KeyCode::Up), Command::MoveLineUp);
    bindings.insert(Key::alt(KeyCode::Down), Command::MoveLineDown);
    let alt_shift = KeyModifiers::ALT | KeyModifiers::SHIFT;
    bindings.insert(Key::new(KeyCode::Up, alt_shift), Command::DuplicateLineUp);
    bindings.insert(
        Key::new(KeyCode::Down, alt_shift),
        Command::DuplicateLineDown,
    );
    bindings.insert(Key::simple(KeyCode::Backspace), Command::DELETE_BACKWARD);
    bindings.insert(Key::simple(KeyCode::Delete), Command::DELETE_FORWARD);
    bindings.insert(Key::ctrl(KeyCode::Char('d')), Command::AddCursorAtNextMatch);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('k')), Command::DELETE_LINE);
    bindings.insert(Key::ctrl(KeyCode::Char('k')), Command::DELETE_TO_LINE_END);
    bindings.insert(
        Key::new(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::ALT),
        Command::AddCursorAbove,
    );
    bindings.insert(
        Key::new(KeyCode::Down, KeyModifiers::CONTROL | KeyModifiers::ALT),
        Command::AddCursorBelow,
    );
    bindings.insert(
        Key::ctrl_shift(KeyCode::Char('l')),
        Command::AddCursorAtAllMatches,
    );
    bindings.insert(Key::ctrl(KeyCode::Char('o')), Command::JumpBack);
    bindings.insert(Key::alt(KeyCode::Left), Command::JumpBack);
    bindings.insert(Key::ctrl(KeyCode::Char('i')), Command::JumpForward);
    bindings.insert(Key::alt(KeyCode::Right), Command::JumpForward);
    // macOS 的终端把 Option+←/→ 发成 Alt+B/F。
    bindings.insert(
        Key::alt(KeyCode::Char('b')),
        Command::Move(Motion::WordLeft, 1),
    );
    bindings.insert(
        Key::alt(KeyCode::Char('f')),
        Command::Move(Motion::WordRight, 1),
    );
    bindings.insert(Key::simple(KeyCode::F(2)), Command::LspHover);
    bindings.insert(Key::simple(KeyCode::F(12)), Command::LspDefinition);
    bindings.insert(Key::shift(KeyCode::F(12)), Command::LspReferences);
    bindings.insert(Key::alt(KeyCode::Enter), Command::LspCodeAction);
    bindings.insert(Key::ctrl(KeyCode::Char('.')), Command::LspCompletion);
    bindings.insert(Key::ctrl(KeyCode::Char(' ')), Command::LspCompletion);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('r')), Command::LspRename);
    bindings.insert(
        Key::ctrl_shift(KeyCode::Char('o')),
        Command::LspDocumentSymbols,
    );
    bindings.insert(Key::ctrl(KeyCode::Char('t')), Command::LspWorkspaceSymbols);
    bindings.insert(Key::ctrl_shift(KeyCode::Char('[')), Command::EditorFold);
    bindings.insert(Key::ctrl_shift(KeyCode::Char(']')), Command::EditorUnfold);

    bindings.insert(Key::shift(KeyCode::Left), Command::Select(Motion::Left, 1));
    bindings.insert(
        Key::shift(KeyCode::Right),
        Command::Select(Motion::Right, 1),
    );
    bindings.insert(Key::shift(KeyCode::Up), Command::Select(Motion::Up, 1));
    bindings.insert(Key::shift(KeyCode::Down), Command::Select(Motion::Down, 1));
    bindings.insert(
        Key::shift(KeyCode::Home),
        Command::Select(Motion::LineStart, 1),
    );
    bindings.insert(
        Key::shift(KeyCode::End),
        Command::Select(Motion::LineEnd, 1),
    );
    bindings.insert(
        Key::ctrl_shift(KeyCode::Left),
        Command::Select(Motion::WordLeft, 1),
    );
    bindings.insert(
        Key::ctrl_shift(KeyCode::Right),
        Command::Select(Motion::WordRight, 1),
    );

    bindings.insert(
        Key::simple(KeyCode::PageUp),
        Command::Move(Motion::PageUp, 1),
    );
    bindings.insert(
        Key::simple(KeyCode::PageDown),
        Command::Move(Motion::PageDown, 1),
    );

    bindings
}

fn default_editor_search_bar_keybindings() -> FxHashMap<Key, Command> {
    let mut bindings = FxHashMap::default();
    bindings.reserve(24);

    bindings.insert(Key::simple(KeyCode::Enter), Command::FindNext);
    bindings.insert(Key::shift(KeyCode::Enter), Command::FindPrev);
    bindings.insert(
        Key::ctrl(KeyCode::Enter),
        Command::EditorSearchBarReplaceCurrent,
    );
    bindings.insert(
        Key::new(KeyCode::Enter, KeyModifiers::CONTROL | KeyModifiers::SHIFT),
        Command::EditorSearchBarReplaceAll,
    );
    bindings.insert(
        Key::simple(KeyCode::Tab),
        Command::EditorSearchBarSwitchField,
    );
    bindings.insert(
        Key::alt(KeyCode::Char('c')),
        Command::EditorSearchBarToggleCaseSensitive,
    );
    bindings.insert(
        Key::alt(KeyCode::Char('x')),
        Command::EditorSearchBarToggleRegex,
    );
    bindings.insert(
        Key::alt(KeyCode::Char('r')),
        Command::EditorSearchBarToggleReplaceMode,
    );
    bindings.insert(
        Key::simple(KeyCode::Left),
        Command::EditorSearchBarCursorLeft,
    );
    bindings.insert(
        Key::simple(KeyCode::Right),
        Command::EditorSearchBarCursorRight,
    );
    bindings.insert(
        Key::simple(KeyCode::Home),
        Command::EditorSearchBarCursorHome,
    );
    bindings.insert(Key::simple(KeyCode::End), Command::EditorSearchBarCursorEnd);
    bindings.insert(
        Key::simple(KeyCode::Backspace),
        Command::EditorSearchBarBackspace,
    );
    bindings.insert(
        Key::simple(KeyCode::Delete),
        Command::EditorSearchBarDeleteForward,
    );

    bindings
}

fn default_sidebar_explorer_keybindings() -> FxHashMap<Key, Command> {
    let mut bindings = FxHashMap::default();
    bindings.reserve(16);

    bindings.insert(Key::simple(KeyCode::Up), Command::ExplorerUp);
    bindings.insert(Key::simple(KeyCode::Down), Command::ExplorerDown);
    bindings.insert(Key::simple(KeyCode::Enter), Command::ExplorerActivate);
    bindings.insert(Key::simple(KeyCode::Right), Command::ExplorerActivate);
    bindings.insert(Key::simple(KeyCode::Left), Command::ExplorerCollapse);
    bindings.insert(Key::simple(KeyCode::PageUp), Command::ExplorerScrollUp);
    bindings.insert(Key::simple(KeyCode::PageDown), Command::ExplorerScrollDown);
    bindings.insert(Key::simple(KeyCode::Char('a')), Command::ExplorerNewFile);
    bindings.insert(Key::shift(KeyCode::Char('a')), Command::ExplorerNewFolder);
    bindings.insert(Key::simple(KeyCode::Char('d')), Command::ExplorerDelete);
    bindings.insert(Key::ctrl(KeyCode::Char('d')), Command::ExplorerDelete);
    bindings.insert(Key::ctrl(KeyCode::Char('c')), Command::ExplorerCopy);
    bindings.insert(Key::ctrl(KeyCode::Char('x')), Command::ExplorerCut);
    bindings.insert(Key::ctrl(KeyCode::Char('v')), Command::ExplorerPaste);

    bindings
}

fn default_command_line_keybindings() -> FxHashMap<Key, Command> {
    let mut bindings = FxHashMap::default();
    bindings.reserve(8);

    bindings.insert(Key::simple(KeyCode::Esc), Command::CommandLineClose);
    bindings.insert(
        Key::simple(KeyCode::Backspace),
        Command::CommandLineBackspace,
    );
    bindings.insert(
        Key::simple(KeyCode::Delete),
        Command::CommandLineDeleteForward,
    );
    let ctrl_u = Key::ctrl(KeyCode::Char('u'));
    bindings.insert(ctrl_u, Command::CommandLineDeleteToStart);
    bindings.insert(Key::simple(KeyCode::Left), Command::CommandLineCursorLeft);
    bindings.insert(Key::simple(KeyCode::Right), Command::CommandLineCursorRight);
    bindings.insert(Key::simple(KeyCode::Home), Command::CommandLineCursorHome);
    bindings.insert(Key::simple(KeyCode::End), Command::CommandLineCursorEnd);
    bindings.insert(Key::simple(KeyCode::Tab), Command::CommandLineComplete);
    bindings.insert(
        Key::simple(KeyCode::BackTab),
        Command::CommandLineCompletePrevious,
    );
    bindings.insert(Key::simple(KeyCode::Up), Command::CommandLineMoveUp);
    bindings.insert(Key::simple(KeyCode::Down), Command::CommandLineMoveDown);
    bindings.insert(Key::simple(KeyCode::Enter), Command::CommandLineConfirm);

    bindings
}

/// 其余的 Ctrl 键在 vim 里也照旧，这两个原来没有用处。
fn default_vim_keybindings() -> FxHashMap<Key, Command> {
    let redo = Command::Vim(VimCommand::Redo { count: 1 });
    let half_page_up = Command::Move(Motion::HalfPageUp, 1);
    FxHashMap::from_iter([
        (Key::ctrl(KeyCode::Char('r')), redo),
        (Key::ctrl(KeyCode::Char('u')), half_page_up),
    ])
}

fn default_overlay_keybindings() -> FxHashMap<Key, Command> {
    let mut bindings = FxHashMap::default();
    bindings.reserve(20);

    bindings.insert(Key::simple(KeyCode::Esc), Command::CloseOverlay);
    bindings.insert(Key::simple(KeyCode::Up), Command::SearchResultsMoveUp);
    bindings.insert(Key::simple(KeyCode::Down), Command::SearchResultsMoveDown);
    bindings.insert(
        Key::simple(KeyCode::Enter),
        Command::SearchResultsOpenSelected,
    );
    bindings.insert(
        Key::simple(KeyCode::Tab),
        Command::SearchResultsToggleExpand,
    );
    bindings.insert(Key::simple(KeyCode::Backspace), Command::OverlayBackspace);
    bindings.insert(Key::simple(KeyCode::PageUp), Command::SearchResultsScrollUp);
    bindings.insert(
        Key::simple(KeyCode::PageDown),
        Command::SearchResultsScrollDown,
    );

    bindings
}

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/adapters/keybinding.rs"]
mod tests;
