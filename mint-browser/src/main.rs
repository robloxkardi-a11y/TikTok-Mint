#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const APP_NAME: &str = "MINT Browser";
const DEFAULT_URL: &str = "chrome://newtab";

#[derive(Debug, Default)]
struct LaunchOptions {
    force_system: bool,
    force_bundled: bool,
    incognito: bool,
    target: Option<String>,
}

fn main() {
    if let Err(error) = run() {
        show_error(&error);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    if !cfg!(target_os = "windows") {
        return Err("Эта сборка MINT Browser предназначена для Windows 11 x64.".to_owned());
    }

    let options = parse_args();
    if options.force_system && options.force_bundled {
        return Err("Используй только один параметр: --system или --bundled.".to_owned());
    }

    let executable = env::current_exe()
        .map_err(|error| format!("Не удалось определить путь MINTBrowser.exe: {error}"))?;
    let app_dir = executable
        .parent()
        .ok_or_else(|| "Не удалось определить папку MINT Browser.".to_owned())?;

    let app_data_root = local_app_data_dir()?.join(APP_NAME);
    let user_data_dir = app_data_root.join("User Data");
    let chrome = if app_data_root.join("full-chrome-profile-cloned.flag").is_file() {
        if options.force_bundled {
            return Err("Этот профиль перенесён из Google Chrome и использует его шифрование. Не запускай MINT с --bundled; используй тот же установленный chrome.exe.".to_owned());
        }
        resolve_migrated_chrome(&app_data_root)?
    } else {
        choose_chrome(app_dir, &options)?
    };
    let extension_dir = app_dir.join("extension");
    let theme_dir = app_dir.join("theme-mint");
    let blocker_dir = app_dir.join("ubol");
    let profile_directory = resolve_profile_directory(&user_data_dir)?;
    prepare_profile(&user_data_dir, &profile_directory)?;
    let restore_marker = app_data_root.join("restore-last-session.once");
    let restore_last_session = restore_marker.is_file();

    let mut command = Command::new(&chrome);
    command
        .arg(format!("--user-data-dir={}", user_data_dir.display()))
        .arg(format!("--profile-directory={profile_directory}"))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-mode")
        .arg("--disable-default-apps")
        .arg("--disable-domain-reliability")
        .arg("--disable-features=MediaRouter")
        .arg("--lang=ru");

    if restore_last_session {
        command.arg("--restore-last-session");
    } else {
        command.arg("--new-window");
    }

    // Load MINT Tools, the bundled uBlock Origin Lite blocker, and the MINT theme.
    // Other extensions already in the dedicated profile remain enabled.
    let mut extension_paths = Vec::new();
    if extension_dir.join("manifest.json").is_file() {
        extension_paths.push(extension_dir.display().to_string());
    }
    if blocker_dir.join("manifest.json").is_file() {
        extension_paths.push(blocker_dir.display().to_string());
    }
    if theme_dir.join("manifest.json").is_file() {
        extension_paths.push(theme_dir.display().to_string());
    }
    if !extension_paths.is_empty() {
        command.arg(format!("--load-extension={}", extension_paths.join(",")));
    }

    if options.incognito {
        command.arg("--incognito");
    }

    if let Some(target) = options.target.as_deref() {
        command.arg(target);
    } else if !restore_last_session {
        command.arg(DEFAULT_URL);
    }

    command
        .spawn()
        .map_err(|error| format!("Не удалось запустить Chromium:\n{}\n\n{error}", chrome.display()))?;

    if restore_last_session {
        // The switch is needed only for the first launch after profile migration.
        let _ = fs::remove_file(&restore_marker);
    }

    Ok(())
}

fn parse_args() -> LaunchOptions {
    let mut options = LaunchOptions::default();

    for argument in env::args().skip(1) {
        match argument.as_str() {
            "--system" => options.force_system = true,
            "--bundled" => options.force_bundled = true,
            "--incognito" => options.incognito = true,
            value if value.starts_with('-') => {}
            value => options.target = Some(normalize_target(value)),
        }
    }

    options
}

fn normalize_target(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return DEFAULT_URL.to_owned();
    }

    let lower = value.to_ascii_lowercase();
    if lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("chrome://")
        || lower.starts_with("chrome-extension://")
        || lower.starts_with("file://")
        || lower.starts_with("view-source:")
    {
        return value.to_owned();
    }

    if !value.chars().any(char::is_whitespace) && value.contains('.') {
        return format!("https://{value}");
    }

    format!("https://duckduckgo.com/?q={}", percent_encode(value))
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn choose_chrome(app_dir: &Path, options: &LaunchOptions) -> Result<PathBuf, String> {
    let bundled = find_bundled_chrome(app_dir);
    let system = find_system_chrome();

    let selected = if options.force_bundled {
        bundled
    } else if options.force_system {
        system
    } else {
        // Prefer an installed stable Chrome so it receives Google's regular
        // security updates. The packaged Chrome for Testing is the fallback.
        system.or(bundled)
    };

    selected.ok_or_else(|| {
        "Не найден Chrome/Chromium. Переустанови MINT Browser с включённым runtime Chromium."
            .to_owned()
    })
}

fn find_bundled_chrome(app_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        app_dir.join("chrome").join("chrome.exe"),
        app_dir.join("chrome-win64").join("chrome.exe"),
        app_dir.join("runtime").join("chrome-win64").join("chrome.exe"),
    ];
    candidates.into_iter().find(|path| path.is_file())
}

fn find_system_chrome() -> Option<PathBuf> {
    let mut candidates = Vec::new();

    for variable in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
        if let Some(base) = env::var_os(variable) {
            candidates.push(
                PathBuf::from(base)
                    .join("Google")
                    .join("Chrome")
                    .join("Application")
                    .join("chrome.exe"),
            );
        }
    }

    candidates.into_iter().find(|path| path.is_file())
}

fn local_app_data_dir() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("LOCALAPPDATA") {
        return Ok(PathBuf::from(path));
    }

    if let Some(path) = env::var_os("USERPROFILE") {
        return Ok(PathBuf::from(path).join("AppData").join("Local"));
    }

    Err("Windows не вернула путь LOCALAPPDATA или USERPROFILE.".to_owned())
}

fn resolve_migrated_chrome(app_data_root: &Path) -> Result<PathBuf, String> {
    let path_file = app_data_root.join("chrome-executable.txt");
    let path_text = fs::read_to_string(&path_file).map_err(|error| {
        format!(
            "Не удалось прочитать путь исходного Chrome {}: {error}",
            path_file.display()
        )
    })?;
    let chrome_path = PathBuf::from(path_text.trim());
    if !chrome_path.is_absolute() || !chrome_path.is_file() {
        return Err(format!(
            "Для перенесённого профиля нужен исходный Google Chrome Stable по пути: {}. Установи/восстанови ту же установку Chrome; fallback Chromium не будет запускаться, чтобы не потерять доступ к зашифрованным данным.",
            chrome_path.display()
        ));
    }
    Ok(chrome_path)
}

fn resolve_profile_directory(user_data_dir: &Path) -> Result<String, String> {
    let app_data_root = user_data_dir
        .parent()
        .ok_or_else(|| "Не удалось определить папку данных MINT Browser.".to_owned())?;
    let profile_file = app_data_root.join("profile-directory.txt");
    let profile_is_configured = profile_file.is_file();
    let profile = if profile_is_configured {
        fs::read_to_string(&profile_file)
            .map_err(|error| format!("Не удалось прочитать {}: {error}", profile_file.display()))?
            .trim()
            .to_owned()
    } else {
        "Default".to_owned()
    };

    if !is_valid_profile_name(&profile) {
        return Err(format!(
            "Недопустимое имя каталога профиля '{}'. Ожидается Default или Profile N.",
            profile
        ));
    }

    let profile_path = user_data_dir.join(&profile);
    if profile_path.exists() && !profile_path.is_dir() {
        return Err(format!(
            "Путь профиля не является папкой: {}",
            profile_path.display()
        ));
    }
    if profile_is_configured && !profile_path.is_dir() {
        return Err(format!(
            "Перенесённый профиль '{}' не найден: {}. Повтори миграцию из Chrome.",
            profile,
            profile_path.display()
        ));
    }

    Ok(profile)
}

fn is_valid_profile_name(name: &str) -> bool {
    name == "Default"
        || name.strip_prefix("Profile ").is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn prepare_profile(user_data_dir: &Path, profile_name: &str) -> Result<(), String> {
    let default_profile = user_data_dir.join(profile_name);
    fs::create_dir_all(&default_profile)
        .map_err(|error| format!("Не удалось создать профиль браузера: {error}"))?;

    // Seed Chromium's native Memory Saver on a fresh profile. Values are from
    // Chromium's public prefs.h: state 2 = enabled, aggressiveness 2 = aggressive.
    // Existing profiles are never overwritten, so the user's later choices win.
    let local_state = user_data_dir.join("Local State");
    create_file_if_missing(
        &local_state,
        br#"{"background_mode":{"enabled":false},"performance_tuning":{"high_efficiency_mode":{"state":2,"aggressiveness":2}}}"#,
    )?;

    // Translate is enabled and Russian is the initial UI/accept language.
    let preferences = default_profile.join("Preferences");
    create_file_if_missing(
        &preferences,
        br#"{"intl":{"accept_languages":"ru,ru-RU"},"translate":{"enabled":true}}"#,
    )?;

    Ok(())
}

fn create_file_if_missing(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("Некорректный путь: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("Не удалось создать {}: {error}", parent.display()))?;

    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        Err(error) => return Err(format!("Не удалось создать {}: {error}", path.display())),
    };

    file.write_all(contents)
        .map_err(|error| format!("Не удалось записать {}: {error}", path.display()))
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(
        window: *mut std::ffi::c_void,
        text: *const u16,
        caption: *const u16,
        kind: u32,
    ) -> i32;
}

#[cfg(windows)]
fn show_error(message: &str) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    let text: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
    let title: Vec<u16> = OsStr::new(APP_NAME).encode_wide().chain(Some(0)).collect();

    unsafe {
        let _ = MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x10);
    }
}

#[cfg(not(windows))]
fn show_error(message: &str) {
    eprintln!("{APP_NAME}: {message}");
}

#[cfg(test)]
mod tests {
    use super::{is_valid_profile_name, normalize_target};

    #[test]
    fn keeps_explicit_urls() {
        assert_eq!(normalize_target("https://example.com"), "https://example.com");
        assert_eq!(normalize_target("chrome://settings"), "chrome://settings");
    }

    #[test]
    fn adds_https_to_domain() {
        assert_eq!(normalize_target("example.com"), "https://example.com");
    }

    #[test]
    fn searches_plain_text() {
        assert_eq!(
            normalize_target("rust browser"),
            "https://duckduckgo.com/?q=rust%20browser"
        );
    }

    #[test]
    fn handles_empty_input() {
        assert_eq!(normalize_target("   "), "chrome://newtab");
    }

    #[test]
    fn accepts_chrome_profile_folder_names() {
        assert!(is_valid_profile_name("Default"));
        assert!(is_valid_profile_name("Profile 1"));
        assert!(is_valid_profile_name("Profile 27"));
    }

    #[test]
    fn rejects_profile_path_traversal() {
        assert!(!is_valid_profile_name(".."));
        assert!(!is_valid_profile_name("../Default"));
        assert!(!is_valid_profile_name("Profile ../"));
        assert!(!is_valid_profile_name("C:\\Windows"));
    }
}
