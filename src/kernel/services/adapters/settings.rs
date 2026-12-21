use crate::core::event::Key;
use crate::core::event::{KeyCode, KeyModifiers};
use crate::kernel::services::ports::settings::Settings;
use crate::kernel::store::CompletionRanker;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;

const SETTINGS_DIR: &str = ".zcode";
const SETTINGS_FILE: &str = "setting.json";
const COMPLETION_RANK_FILE: &str = "completion_rank.json";

pub fn get_settings_path() -> Option<PathBuf> {
    get_cache_dir().map(|dir| dir.join(SETTINGS_DIR).join(SETTINGS_FILE))
}

pub fn ensure_settings_file() -> std::io::Result<PathBuf> {
    let path = get_settings_path().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "Cannot determine settings directory",
        )
    })?;
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }
    if !path.exists() {
        let content =
            serde_json::to_string_pretty(&Settings::default()).unwrap_or_else(|_| "{}".to_string());
        std::fs::write(&path, content)?;
    }
    Ok(path)
}

/// 读设置文件；还没有就用默认值。读不了或格式不对时，返回能给用户看的原因。
pub fn load_settings() -> Result<Settings, String> {
    let Some(path) = get_settings_path().filter(|path| path.exists()) else {
        return Ok(Settings::default());
    };
    std::fs::read_to_string(path)
        .map_err(|error| error.to_string())
        .and_then(|data| serde_json::from_str(&data).map_err(|error| error.to_string()))
        .map_err(|error| format!("{SETTINGS_FILE} ignored: {error}"))
}

pub fn parse_keybinding(value: &str) -> Option<Key> {
    let mut modifiers = KeyModifiers::NONE;
    let mut key_part: Option<&str> = None;
    for part in value.split('+').map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= KeyModifiers::CONTROL,
            "shift" => modifiers |= KeyModifiers::SHIFT,
            "alt" | "option" => modifiers |= KeyModifiers::ALT,
            "super" | "meta" | "cmd" | "command" => modifiers |= KeyModifiers::SUPER,
            _ => key_part = Some(part),
        }
    }
    let code = parse_key_code(key_part?)?;
    Some(Key::new(code, modifiers).normalized())
}

fn parse_key_code(value: &str) -> Option<KeyCode> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }

    let v_lc = v.to_ascii_lowercase();
    let code = match v_lc.as_str() {
        "enter" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "esc" | "escape" => KeyCode::Esc,
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "space" => KeyCode::Char(' '),
        _ if v_lc.starts_with('f') => {
            let n = v_lc.strip_prefix('f')?.parse::<u8>().ok()?;
            KeyCode::F(n)
        }
        _ => {
            let mut chars = v.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            KeyCode::Char(ch)
        }
    };

    Some(code)
}

/// zcode 自己的缓存目录，设置、补全排序、最近文件都放在这里。
pub fn app_cache_dir() -> Option<PathBuf> {
    get_cache_dir().map(|dir| dir.join(SETTINGS_DIR))
}

pub fn completion_ranker_path() -> Option<PathBuf> {
    app_cache_dir().map(|dir| dir.join(COMPLETION_RANK_FILE))
}

pub fn load_completion_ranker() -> CompletionRanker {
    let Some(path) = completion_ranker_path() else {
        return CompletionRanker::default();
    };
    let Ok(file) = File::open(path) else {
        return CompletionRanker::default();
    };

    serde_json::from_reader(BufReader::new(file)).unwrap_or_default()
}

pub fn save_completion_ranker(ranker: &CompletionRanker) -> bool {
    let Some(path) = completion_ranker_path() else {
        return false;
    };
    if let Some(parent) = path.parent() {
        if !parent.exists() && std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }

    let Ok(file) = File::create(path) else {
        return false;
    };
    let mut writer = BufWriter::new(file);
    if serde_json::to_writer(&mut writer, ranker).is_err() {
        return false;
    }

    writer.flush().is_ok()
}

fn get_cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var("HOME")
            .ok()
            .map(|home| PathBuf::from(home).join("Library/Caches"))
    }

    #[cfg(target_os = "linux")]
    {
        std::env::var("XDG_CACHE_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|home| PathBuf::from(home).join(".cache"))
            })
    }

    #[cfg(target_os = "windows")]
    {
        std::env::var("LOCALAPPDATA")
            .ok()
            .map(PathBuf::from)
            .or_else(|| std::env::var("APPDATA").ok().map(PathBuf::from))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}
