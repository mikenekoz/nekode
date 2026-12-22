use super::recent_files::FILE_NAME as RECENT_FILES_FILE;
use crate::core::event::Key;
use crate::core::event::{KeyCode, KeyModifiers};
use crate::kernel::services::ports::settings::Settings;
use crate::kernel::store::CompletionRanker;
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

/// 缓存文件夹里放 nekode 的东西的地方。
const CACHE_DIR: &str = ".nekode";
/// 改名之前叫 zcode 时用的文件夹。
const OLD_CACHE_DIR: &str = ".zcode";
const SETTINGS_FILE: &str = "setting.json";
const COMPLETION_RANK_FILE: &str = "completion_rank.json";

/// 第一次启动新版本时，把旧版本留下的设置、补全习惯和最近文件搬过来。
pub fn adopt_old_files() -> std::io::Result<()> {
    let Some(cache) = get_cache_dir() else {
        return Ok(());
    };
    if let Some(settings) = get_settings_path() {
        adopt_old_settings(&cache, &settings)?;
    }
    copy_old_cache(&cache)
}

/// 设置以前放在缓存文件夹里，清缓存时会一起没了，所以搬出来。改名前的文件夹留着不动。
fn adopt_old_settings(cache: &Path, settings: &Path) -> std::io::Result<()> {
    let [misplaced, before_rename] =
        [CACHE_DIR, OLD_CACHE_DIR].map(|dir| cache.join(dir).join(SETTINGS_FILE));
    let is_misplaced = misplaced.exists();
    if settings.exists() || !(is_misplaced || before_rename.exists()) {
        return Ok(());
    }
    if let Some(folder) = settings.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if is_misplaced {
        std::fs::copy(&misplaced, settings)?;
        // 留着的话，会让人以为改它还有用。
        std::fs::remove_file(misplaced)
    } else {
        std::fs::copy(before_rename, settings).map(|_| ())
    }
}

/// 改名前的补全习惯和最近文件抄一份，旧的留着不动。
fn copy_old_cache(cache: &Path) -> std::io::Result<()> {
    let (old, new) = (cache.join(OLD_CACHE_DIR), cache.join(CACHE_DIR));
    if new.exists() || !old.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(&new)?;
    for name in [COMPLETION_RANK_FILE, RECENT_FILES_FILE] {
        if old.join(name).exists() {
            std::fs::copy(old.join(name), new.join(name))?;
        }
    }
    Ok(())
}

/// `$XDG_CONFIG_HOME/nekode/setting.json`，默认在 `~/.config` 下。
pub fn get_settings_path() -> Option<PathBuf> {
    let from_env = |name| std::env::var_os(name).filter(|dir| !dir.is_empty());
    let config = from_env("XDG_CONFIG_HOME").map(PathBuf::from);
    let config = config.or_else(|| Some(Path::new(&from_env("HOME")?).join(".config")))?;
    Some(config.join("nekode").join(SETTINGS_FILE))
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
    let name = value.to_ascii_lowercase();
    let mut chars = value.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return Some(KeyCode::Char(ch));
    }
    let code = match name.as_str() {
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
        _ => KeyCode::F(name.strip_prefix('f')?.parse().ok()?),
    };
    Some(code)
}

/// nekode 自己的缓存目录，补全排序、最近文件都放在这里。丢了也不要紧。
pub fn app_cache_dir() -> Option<PathBuf> {
    get_cache_dir().map(|dir| dir.join(CACHE_DIR))
}

fn completion_ranker_path() -> Option<PathBuf> {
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

#[cfg(test)]
#[path = "../../../../tests/unit/kernel/services/adapters/settings.rs"]
mod tests;
