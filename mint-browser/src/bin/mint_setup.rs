#[path = "../adblock.rs"]
mod adblock;

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const SNAPSHOT_LAST_CHANGE_URL: &str =
    "https://storage.googleapis.com/chromium-browser-snapshots/Win_x64/LAST_CHANGE";
const SNAPSHOT_BASE_URL: &str = "https://storage.googleapis.com/chromium-browser-snapshots/Win_x64";
const MAX_CHROMIUM_ZIP_BYTES: u64 = 1_500 * 1024 * 1024;
const MAX_CHROMIUM_UNPACKED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_CHROMIUM_ZIP_ENTRIES: usize = 100_000;

#[cfg(windows)]
mod win_api {
    use std::ffi::OsStr;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::PathBuf;

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_WRITE: u32 = 0x20006;
    const REG_DWORD: u32 = 4;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetFolderPathW(
            hwnd: isize,
            csidl: i32,
            token: isize,
            flags: u32,
            psz_path: *mut u16,
        ) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: isize,
            sub_key: *const u16,
            reserved: u32,
            class: *const u16,
            options: u32,
            sam_desired: u32,
            security_attrs: *const u8,
            phk_result: *mut isize,
            disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteTreeW(hkey: isize, sub_key: *const u16) -> i32;
        fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub fn show_info(title: &str, message: &str) {
        let t = to_wide(title);
        let m = to_wide(message);
        unsafe {
            MessageBoxW(0, m.as_ptr(), t.as_ptr(), 0x0000_0040);
        }
    }

    pub fn show_error(title: &str, message: &str) {
        let t = to_wide(title);
        let m = to_wide(message);
        unsafe {
            MessageBoxW(0, m.as_ptr(), t.as_ptr(), 0x0000_0010);
        }
    }

    pub fn special_folder(csidl: i32) -> Option<PathBuf> {
        let mut buf = [0u16; 260];
        let hr = unsafe { SHGetFolderPathW(0, csidl, 0, 0, buf.as_mut_ptr()) };
        if hr == 0 {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])))
        } else {
            None
        }
    }

    pub fn desktop_dir() -> Option<PathBuf> {
        special_folder(0x0010)
    }

    pub fn start_menu_programs_dir() -> Option<PathBuf> {
        special_folder(0x0002)
    }

    fn write_policy_dwords(subkey: &str, entries: &[(&str, u32)]) {
        let sub_w = to_wide(subkey);
        let mut hkey: isize = 0;
        let res = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_WRITE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if res != 0 {
            return;
        }
        for (name, val) in entries {
            let name_w = to_wide(name);
            let bytes = val.to_le_bytes();
            unsafe {
                RegSetValueExW(hkey, name_w.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4);
            }
        }
        for removed in [
            "TranslateEnabled",
            "LiveCaptionEnabled",
            "LiveTranslateEnabled",
        ] {
            let rem_w = to_wide(removed);
            unsafe {
                RegDeleteValueW(hkey, rem_w.as_ptr());
            }
        }
        unsafe {
            RegCloseKey(hkey);
        }
    }

    const REG_SZ: u32 = 1;

    fn write_reg_sz(subkey: &str, name: Option<&str>, value: &str) -> bool {
        let sub_w = to_wide(subkey);
        let mut hkey: isize = 0;
        let res = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_WRITE,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if res != 0 {
            return false;
        }
        let val_w = to_wide(value);
        let name_w = name.map(to_wide);
        let name_ptr = name_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        let set_result = unsafe {
            RegSetValueExW(
                hkey,
                name_ptr,
                0,
                REG_SZ,
                val_w.as_ptr() as *const u8,
                (val_w.len() * 2) as u32,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        set_result == 0
    }

    pub fn register_native_messaging_host(manifest_path: &std::path::Path) -> Result<(), String> {
        let manifest = manifest_path.to_string_lossy();
        let chrome_ok = write_reg_sz(
            "Software\\Google\\Chrome\\NativeMessagingHosts\\com.mint.browser",
            None,
            &manifest,
        );
        let chromium_ok = write_reg_sz(
            "Software\\Chromium\\NativeMessagingHosts\\com.mint.browser",
            None,
            &manifest,
        );
        if !chrome_ok && !chromium_ok {
            return Err(
                "Windows не разрешил записать ключи регистрации Native Messaging".to_string(),
            );
        }
        Ok(())
    }

    pub fn unregister_native_messaging_host() {
        let chrome = to_wide("Software\\Google\\Chrome\\NativeMessagingHosts\\com.mint.browser");
        let chromium = to_wide("Software\\Chromium\\NativeMessagingHosts\\com.mint.browser");
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, chrome.as_ptr());
            RegDeleteTreeW(HKEY_CURRENT_USER, chromium.as_ptr());
        }
    }

    pub fn register_default_browser(exe_path: &std::path::Path) {
        let exe = exe_path.to_string_lossy();
        let cmd = format!("\"{}\" \"%1\"", exe);
        let icon = format!("{},0", exe);

        write_reg_sz(
            "Software\\Classes\\MINTBrowserHTML",
            None,
            "MINT Browser Document",
        );
        write_reg_sz(
            "Software\\Classes\\MINTBrowserHTML\\DefaultIcon",
            None,
            &icon,
        );
        write_reg_sz(
            "Software\\Classes\\MINTBrowserHTML\\shell\\open\\command",
            None,
            &cmd,
        );

        write_reg_sz(
            "Software\\MINTBrowser\\Capabilities",
            Some("ApplicationName"),
            "MINT Browser",
        );
        write_reg_sz(
            "Software\\MINTBrowser\\Capabilities",
            Some("ApplicationDescription"),
            "Быстрый и лёгкий браузер MINT",
        );
        write_reg_sz(
            "Software\\MINTBrowser\\Capabilities\\URLAssociations",
            Some("http"),
            "MINTBrowserHTML",
        );
        write_reg_sz(
            "Software\\MINTBrowser\\Capabilities\\URLAssociations",
            Some("https"),
            "MINTBrowserHTML",
        );
        write_reg_sz(
            "Software\\MINTBrowser\\Capabilities\\FileAssociations",
            Some(".html"),
            "MINTBrowserHTML",
        );
        write_reg_sz(
            "Software\\MINTBrowser\\Capabilities\\FileAssociations",
            Some(".htm"),
            "MINTBrowserHTML",
        );
        write_reg_sz(
            "Software\\RegisteredApplications",
            Some("MINT Browser"),
            "Software\\MINTBrowser\\Capabilities",
        );
    }

    pub fn apply_anti_telemetry_policies() {
        let policies: &[(&str, u32)] = &[
            ("MetricsReportingEnabled", 0),
            ("UrlKeyedAnonymizedDataCollectionEnabled", 0),
            ("SafeBrowsingEnabled", 1),
            ("SpellCheckServiceEnabled", 0),
            ("FeedbackSurveysEnabled", 0),
            ("UserFeedbackAllowed", 0),
            ("PromotionalTabsEnabled", 0),
            ("BrowserSignin", 0),
            ("SyncDisabled", 1),
            ("NetworkPredictionOptions", 2),
            ("BackgroundModeEnabled", 0),
            ("AutofillAddressEnabled", 0),
            ("AutofillCreditCardEnabled", 0),
            ("PasswordManagerEnabled", 0),
            ("PrivacySandboxPromptEnabled", 0),
            ("PrivacySandboxAdTopicsEnabled", 0),
            ("PrivacySandboxSiteEnabledAdsEnabled", 0),
            ("PrivacySandboxAdMeasurementEnabled", 0),
            ("WebRtcEventLogCollectionAllowed", 0),
            ("CloudReportingEnabled", 0),
            ("GenAILocalFoundationalModelSettings", 1),
            ("GenAISettings", 2),
            ("TabOrganizerSettings", 2),
            ("HistorySearchSettings", 2),
            ("CreateThemesSettings", 2),
            ("HelpMeWriteSettings", 2),
            ("LensOverlaySettings", 1),
            ("PaymentMethodQueryEnabled", 0),
            ("ShoppingListEnabled", 0),
            ("EnableMediaRouter", 0),
            ("ShowCastIconInToolbar", 0),
            ("SideSearchEnabled", 0),
            ("SearchCompanionEnabled", 0),
            ("ShowAppsShortcutInBookmarkBar", 0),
            ("DefaultNotificationsSetting", 2),
            ("DefaultGeolocationSetting", 2),
            ("ExtensionManifestV2Availability", 2),
        ];
        write_policy_dwords("Software\\Policies\\Chromium", policies);
        write_policy_dwords("Software\\Policies\\Google\\Chrome", policies);
    }

    pub fn remove_anti_telemetry_policies() {
        let k1 = to_wide("Software\\Policies\\Chromium");
        let k2 = to_wide("Software\\Policies\\Google\\Chrome");
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, k1.as_ptr());
            RegDeleteTreeW(HKEY_CURRENT_USER, k2.as_ptr());
        }
    }
}

#[cfg(not(windows))]
mod win_api {
    use std::path::PathBuf;

    pub fn show_info(title: &str, message: &str) {
        println!("{}: {}", title, message);
    }
    pub fn show_error(title: &str, message: &str) {
        eprintln!("{}: {}", title, message);
    }
    pub fn desktop_dir() -> Option<PathBuf> {
        std::env::var("HOME")
            .ok()
            .map(|h| PathBuf::from(h).join("Desktop"))
    }
    pub fn start_menu_programs_dir() -> Option<PathBuf> {
        None
    }
    pub fn register_default_browser(_exe_path: &std::path::Path) {}
    pub fn register_native_messaging_host(_manifest_path: &std::path::Path) -> Result<(), String> {
        Ok(())
    }
    pub fn unregister_native_messaging_host() {}
    pub fn apply_anti_telemetry_policies() {}
    pub fn remove_anti_telemetry_policies() {}
}

fn install_builtin_translate_extension(target_dir: &Path) -> Result<(), String> {
    let ext_dir = target_dir.join("extension").join("mint-translate");
    fs::create_dir_all(&ext_dir).map_err(|error| {
        format!(
            "Не удалось создать каталог встроенного расширения {}: {}",
            ext_dir.display(),
            error
        )
    })?;

    let files = [
        (
            "manifest.json",
            include_str!("../../extension/mint-translate/manifest.json"),
        ),
        (
            "background.js",
            include_str!("../../extension/mint-translate/background.js"),
        ),
        (
            "popup.html",
            include_str!("../../extension/mint-translate/popup.html"),
        ),
        (
            "popup.js",
            include_str!("../../extension/mint-translate/popup.js"),
        ),
        (
            "adblock-rules.json",
            include_str!("../../extension/mint-translate/adblock-rules.json"),
        ),
    ];
    for (name, contents) in files {
        let destination = ext_dir.join(name);
        fs::write(&destination, contents).map_err(|error| {
            format!(
                "Не удалось записать файл расширения {}: {}",
                destination.display(),
                error
            )
        })?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_symlink() {
            // Never follow symlinks from a source package into the install tree.
            continue;
        } else if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

fn install_dir() -> Result<PathBuf, String> {
    let local_app_data = env::var("LOCALAPPDATA")
        .map_err(|_| "Windows не передал переменную LOCALAPPDATA.".to_string())?;
    Ok(PathBuf::from(local_app_data).join("MINTbrowser"))
}

#[allow(dead_code)]
fn extract_win64_chrome_url(json: &str) -> Option<String> {
    let stable_idx = json.find("\"Stable\"")?;
    let after_stable = &json[stable_idx..];
    let chrome_idx = after_stable.find("\"chrome\"")?;
    let after_chrome = &after_stable[chrome_idx..];

    let win64_pos = after_chrome.find("\"win64\"")?;
    let after_win64 = &after_chrome[win64_pos..];
    let url_key = after_win64.find("\"url\"")?;
    let after_key = &after_win64[url_key + 5..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    let rest = after_colon.strip_prefix('"')?;
    let end_quote = rest.find('"')?;
    Some(rest[..end_quote].to_string())
}

fn validate_chromium_download_url(raw: &str) -> Result<url::Url, String> {
    if raw.len() > 2_048 {
        return Err("URL загрузки Chromium слишком длинный".to_string());
    }
    let parsed =
        url::Url::parse(raw).map_err(|_| "Некорректный URL архива Chromium".to_string())?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("storage.googleapis.com")
        || parsed.username() != ""
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.port().map(|port| port != 443).unwrap_or(false)
        || !parsed
            .path()
            .starts_with("/chromium-browser-snapshots/Win_x64/")
    {
        return Err(
            "Разрешена только HTTPS-загрузка из каталога Chromium Win_x64 в storage.googleapis.com"
                .to_string(),
        );
    }
    Ok(parsed)
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let validated = validate_chromium_download_url(url)?;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(std::time::Duration::from_secs(180))
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(120))
        .timeout_write(std::time::Duration::from_secs(30))
        .build();
    let response = agent
        .get(validated.as_str())
        .call()
        .map_err(|error| format!("Ошибка HTTP-запроса Chromium: {}", error))?;

    let total = match response.header("Content-Length") {
        Some(value) => {
            let parsed = value
                .parse::<u64>()
                .map_err(|_| "Сервер вернул некорректный Content-Length".to_string())?;
            if parsed == 0 || parsed > MAX_CHROMIUM_ZIP_BYTES {
                return Err("Размер архива Chromium выходит за допустимые пределы".to_string());
            }
            Some(parsed)
        }
        None => None,
    };

    let mut reader = response.into_reader();
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|error| {
            format!(
                "Не удалось создать временный архив {}: {}",
                dest.display(),
                error
            )
        })?;
    let mut buffer = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_pct = 101u64;

    let download_result = (|| -> Result<(), String> {
        loop {
            let count = reader
                .read(&mut buffer)
                .map_err(|error| format!("Ошибка чтения потока Chromium: {}", error))?;
            if count == 0 {
                break;
            }
            downloaded = downloaded.saturating_add(count as u64);
            if downloaded > MAX_CHROMIUM_ZIP_BYTES {
                return Err("Архив Chromium превысил лимит 1,5 GiB".to_string());
            }
            out.write_all(&buffer[..count])
                .map_err(|error| format!("Ошибка записи архива Chromium: {}", error))?;

            if let Some(expected) = total {
                let percent = downloaded.saturating_mul(100) / expected;
                if percent != last_pct && (percent % 5 == 0 || percent == 100) {
                    print!(
                        "\rСкачивание: {}% ({:.1} / {:.1} МБ)",
                        percent,
                        downloaded as f64 / 1_048_576.0,
                        expected as f64 / 1_048_576.0
                    );
                    let _ = io::stdout().flush();
                    last_pct = percent;
                }
            }
        }
        if downloaded == 0
            || total
                .map(|expected| expected != downloaded)
                .unwrap_or(false)
        {
            return Err("Загруженный архив Chromium пустой или имеет неполный размер".to_string());
        }
        out.sync_all()
            .map_err(|error| format!("Не удалось сбросить архив на диск: {}", error))?;
        Ok(())
    })();
    drop(out);
    if let Err(error) = download_result {
        let _ = fs::remove_file(dest);
        return Err(error);
    }
    println!();
    Ok(())
}

fn extract_zip(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("Не удалось открыть архив: {}", e))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Повреждённый ZIP-архив: {}", e))?;

    fs::create_dir(dest_dir).map_err(|e| {
        format!(
            "Не удалось создать новую папку распаковки {}: {}",
            dest_dir.display(),
            e
        )
    })?;

    let total = archive.len();
    if total == 0 || total > MAX_CHROMIUM_ZIP_ENTRIES {
        return Err("ZIP-архив Chromium содержит недопустимое количество записей".to_string());
    }
    let mut declared_unpacked = 0u64;
    let mut actual_unpacked = 0u64;
    for i in 0..total {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Ошибка чтения записи ZIP: {}", e))?;

        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            return Err("ZIP-архив Chromium содержит небезопасный путь".to_string());
        };
        declared_unpacked = declared_unpacked.saturating_add(entry.size());
        if declared_unpacked > MAX_CHROMIUM_UNPACKED_BYTES {
            return Err("Распакованный Chromium превышает лимит 4 GiB".to_string());
        }
        if entry
            .unix_mode()
            .map(|mode| (mode & 0o170000) == 0o120000)
            .unwrap_or(false)
        {
            return Err("ZIP-архив Chromium содержит символическую ссылку".to_string());
        }
        let out_path = dest_dir.join(rel_path);

        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Не удалось создать каталог {}: {}", out_path.display(), e))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("Не удалось создать каталог {}: {}", parent.display(), e)
                })?;
            }
            let mut outfile = File::create(&out_path)
                .map_err(|e| format!("Не удалось создать файл {}: {}", out_path.display(), e))?;
            let copied = io::copy(&mut entry, &mut outfile)
                .map_err(|e| format!("Ошибка распаковки {}: {}", out_path.display(), e))?;
            actual_unpacked = actual_unpacked.saturating_add(copied);
            if actual_unpacked > MAX_CHROMIUM_UNPACKED_BYTES {
                return Err(
                    "Фактический объём распаковки Chromium превышает лимит 4 GiB".to_string(),
                );
            }
        }

        if total > 0 && (i + 1) % 25 == 0 {
            print!("\rРаспаковка: {}/{} файлов", i + 1, total);
            let _ = io::stdout().flush();
        }
    }
    println!("\rРаспаковка: {}/{} файлов", total, total);
    Ok(())
}

fn activate_chromium_snapshot(staging_root: &Path, chrome_dir: &Path) -> Result<(), String> {
    let candidate = staging_root.join("chrome-win");
    let candidate_meta = fs::symlink_metadata(&candidate)
        .map_err(|error| format!("В staging-каталоге отсутствует chrome-win: {}", error))?;
    if !candidate_meta.is_dir() || candidate_meta.file_type().is_symlink() {
        return Err("Каталог нового Chromium отсутствует или является ссылкой".to_string());
    }
    let candidate_exe = candidate.join("chrome.exe");
    let exe_meta = fs::symlink_metadata(&candidate_exe)
        .map_err(|error| format!("В архиве отсутствует chrome-win/chrome.exe: {}", error))?;
    if !exe_meta.is_file() || exe_meta.file_type().is_symlink() {
        return Err("chrome-win/chrome.exe не является обычным файлом".to_string());
    }

    let had_previous = match fs::symlink_metadata(chrome_dir) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => true,
        Ok(_) => {
            return Err(format!(
                "Текущий каталог Chromium не является обычным каталогом: {}",
                chrome_dir.display()
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("Не удалось проверить текущий Chromium: {}", error)),
    };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let previous = chrome_dir.with_file_name(format!(
        "chrome-win64-previous-{}-{}",
        std::process::id(),
        nonce
    ));

    if had_previous {
        fs::rename(chrome_dir, &previous).map_err(|error| {
            format!(
                "Не удалось сохранить текущий Chromium перед обновлением: {}",
                error
            )
        })?;
    }
    if let Err(error) = fs::rename(&candidate, chrome_dir) {
        if had_previous {
            if let Err(restore_error) = fs::rename(&previous, chrome_dir) {
                return Err(format!(
                    "Не удалось активировать новый Chromium: {}; также не удалось вернуть предыдущую версию: {}. Резервная папка: {}",
                    error, restore_error, previous.display()
                ));
            }
        }
        return Err(format!("Не удалось активировать новый Chromium: {}", error));
    }

    // The new engine is live. Cleanup failures are non-fatal: retaining the old
    // version is safer than reporting a failed update after successful activation.
    let _ = fs::remove_dir_all(staging_root);
    if had_previous {
        if let Err(error) = fs::remove_dir_all(&previous) {
            eprintln!(
                "[WARN] Не удалось удалить резерв Chromium {}: {}",
                previous.display(),
                error
            );
        }
    }
    Ok(())
}

fn trim_chromium_bloat(chrome_dir: &Path) {
    // 1. Оставляем только нужные языковые пакеты (ru и en-US)
    let locales_dir = chrome_dir.join("locales");
    if let Ok(entries) = fs::read_dir(&locales_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s != "ru.pak" && s != "en-US.pak" {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    // 2. Удаляем предзагруженные модули Privacy Sandbox и MEI
    for dir_name in ["PrivacySandboxAttestationsPreloaded", "MEIPreload"] {
        let p = chrome_dir.join(dir_name);
        if p.is_dir() {
            let _ = fs::remove_dir_all(p);
        }
    }

    // 3. Удаляем вспомогательные сервисы уведомлений, elevation и WER-репортинга
    for file_name in [
        "notification_helper.exe",
        "elevation_service.exe",
        "chrome_wer.dll",
    ] {
        let p = chrome_dir.join(file_name);
        if p.is_file() {
            let _ = fs::remove_file(p);
        }
    }
}

#[cfg(windows)]
fn create_shortcut(target_exe: &Path, lnk_path: &Path) -> Result<(), String> {
    if let Some(parent) = lnk_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let sl = mslnk::ShellLink::new(target_exe)
        .map_err(|e| format!("Ошибка создания ярлыка {}: {}", lnk_path.display(), e))?;

    sl.create_lnk(lnk_path)
        .map_err(|e| format!("Ошибка записи ярлыка {}: {}", lnk_path.display(), e))?;

    Ok(())
}

#[cfg(not(windows))]
fn create_shortcut(_target_exe: &Path, _lnk_path: &Path) -> Result<(), String> {
    Ok(())
}

fn remove_shortcuts() {
    if let Some(desktop) = win_api::desktop_dir() {
        let _ = fs::remove_file(desktop.join("MINT Browser.lnk"));
    }
    if let Some(programs) = win_api::start_menu_programs_dir() {
        let _ = fs::remove_file(programs.join("MINT Browser.lnk"));
    }
}

fn json_escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--uninstall") {
        let Ok(target_dir) = install_dir() else {
            win_api::show_error("MINT Browser", "Windows не передал LOCALAPPDATA.");
            return;
        };
        remove_shortcuts();
        win_api::unregister_native_messaging_host();
        win_api::remove_anti_telemetry_policies();
        let _ = fs::remove_dir_all(target_dir.join("Secrets"));
        let _ = fs::remove_dir_all(target_dir.join("runtime"));
        for name in [
            "mint-native-host.exe",
            "mint-native-host.json",
            "mint-profile.exe",
            "mint-monitor.exe",
        ] {
            let _ = fs::remove_file(target_dir.join(name));
        }
        win_api::show_info(
            "MINT Browser",
            "Ярлыки, политики и движок удалены. Данные профиля в User Data сохранены.",
        );
        return;
    }

    let target_dir = match install_dir() {
        Ok(d) => d,
        Err(e) => {
            win_api::show_error("Установка MINT Browser", &e);
            return;
        }
    };

    let exe_path = match env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            win_api::show_error("Установка MINT Browser", &format!("Ошибка пути: {}", e));
            return;
        }
    };
    let setup_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));

    println!("=== Установка MINT Browser (Pure Rust + Anti-Telemetry) ===");
    println!("Папка установки: {}", target_dir.display());

    if let Err(e) = fs::create_dir_all(&target_dir) {
        win_api::show_error(
            "Установка MINT Browser",
            &format!("Не удалось создать папку: {}", e),
        );
        return;
    }

    let launcher_src = setup_dir.join("mint-browser.exe");
    let launcher_dst = target_dir.join("mint-browser.exe");
    if launcher_src.is_file() {
        if let Err(e) = fs::copy(&launcher_src, &launcher_dst) {
            win_api::show_error(
                "Установка MINT Browser",
                &format!("Не удалось скопировать mint-browser.exe: {}", e),
            );
            return;
        }
        println!("[OK] Скопирован mint-browser.exe");
    } else if !launcher_dst.is_file() {
        win_api::show_error(
            "Установка MINT Browser",
            "Положите mint-browser.exe рядом с mint-setup.exe перед установкой.",
        );
        return;
    }

    // Preserve an existing user configuration during reinstall/update. Copy the
    // balanced defaults only on first install; the Low RAM preset remains a sample.
    let target_ini = target_dir.join("mint.ini");
    if !target_ini.exists() && setup_dir.join("mint.ini").is_file() {
        if let Err(error) = fs::copy(setup_dir.join("mint.ini"), &target_ini) {
            win_api::show_error(
                "Установка MINT Browser",
                &format!("Не удалось установить mint.ini: {}", error),
            );
            return;
        }
    }
    let low_ram_source = setup_dir.join("mint-low-ram.ini.example");
    let low_ram_target = target_dir.join("mint-low-ram.ini.example");
    if !low_ram_target.exists() && low_ram_source.is_file() {
        if let Err(error) = fs::copy(&low_ram_source, &low_ram_target) {
            win_api::show_error(
                "Установка MINT Browser",
                &format!("Не удалось скопировать пример Low RAM: {}", error),
            );
            return;
        }
    }
    if setup_dir.join("extension").is_dir() {
        if let Err(error) =
            copy_dir_recursive(&setup_dir.join("extension"), &target_dir.join("extension"))
        {
            win_api::show_error(
                "Установка MINT Browser",
                &format!(
                    "Не удалось скопировать дополнительные расширения: {}",
                    error
                ),
            );
            return;
        }
    }
    if let Err(error) = install_builtin_translate_extension(&target_dir) {
        win_api::show_error("Установка MINT Browser", &error);
        return;
    }
    println!("[OK] Установлен встроенный ИИ-переводчик mint-translate");
    // Optional companion binaries are copied next to the launcher. Native Host
    // uses the fixed extension ID declared by the extension manifest.
    for binary in [
        "mint-native-host.exe",
        "mint-profile.exe",
        "mint-monitor.exe",
    ] {
        let source = setup_dir.join(binary);
        let destination = target_dir.join(binary);
        if source.is_file() {
            if let Err(error) = fs::copy(&source, &destination) {
                win_api::show_error(
                    "Установка MINT Browser",
                    &format!("Не удалось скопировать {}: {}", binary, error),
                );
                return;
            }
        }
    }
    let native_host_exe = target_dir.join("mint-native-host.exe");
    if native_host_exe.is_file() {
        let native_manifest = target_dir.join("mint-native-host.json");
        let manifest_json = format!(
            "{{\"name\":\"com.mint.browser\",\"description\":\"MINT Rust Native Host\",\"path\":\"{}\",\"type\":\"stdio\",\"allowed_origins\":[\"chrome-extension://jjbceendgpegnfldahbbgkieeadgcfai/\"]}}\n",
            json_escape(&native_host_exe.to_string_lossy())
        );
        if let Err(error) = fs::write(&native_manifest, manifest_json) {
            win_api::show_error(
                "Установка MINT Browser",
                &format!("Не удалось создать Native Messaging manifest: {}", error),
            );
            return;
        }
        match win_api::register_native_messaging_host(&native_manifest) {
            Ok(()) => println!("[OK] Зарегистрирован Rust Native Messaging Host для AI Translate"),
            Err(error) => win_api::show_error(
                "MINT AI Translate",
                &format!("Не удалось зарегистрировать Native Messaging Host: {}\nПереводчик сохранит HTTPS fallback.", error),
            ),
        }
    } else {
        println!(
            "[WARN] mint-native-host.exe не найден: AI Translate сохранит прямой HTTPS fallback"
        );
    }
    if setup_dir.join("theme-mint").is_dir() {
        if let Err(error) = copy_dir_recursive(
            &setup_dir.join("theme-mint"),
            &target_dir.join("theme-mint"),
        ) {
            win_api::show_error(
                "Установка MINT Browser",
                &format!("Не удалось скопировать тему MINT: {}", error),
            );
            return;
        }
    }

    let runtime_dir = target_dir.join("runtime");
    let chrome_dir = runtime_dir.join("chrome-win64");
    let update_mode = args.iter().any(|a| a == "--update");
    let chrome_exe = chrome_dir.join("chrome.exe");

    // Never delete the installed engine before the replacement has been
    // downloaded, validated and extracted. `--update` forces a new snapshot.
    if update_mode || !chrome_exe.is_file() {
        println!("[1/3] Запрос последней сборки Chromium (win64)...");
        let metadata_agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(std::time::Duration::from_secs(20))
            .timeout_connect(std::time::Duration::from_secs(8))
            .timeout_read(std::time::Duration::from_secs(10))
            .build();
        let rev = match metadata_agent.get(SNAPSHOT_LAST_CHANGE_URL).call() {
            Ok(response) => {
                let mut body = String::new();
                if let Err(error) = response.into_reader().take(64).read_to_string(&mut body) {
                    win_api::show_error(
                        "Установка MINT Browser",
                        &format!("Ошибка ответа LAST_CHANGE: {}", error),
                    );
                    return;
                }
                body.trim().to_string()
            }
            Err(error) => {
                win_api::show_error(
                    "Установка MINT Browser",
                    &format!("Ошибка загрузки LAST_CHANGE: {}", error),
                );
                return;
            }
        };
        if rev.is_empty() || rev.len() > 16 || !rev.bytes().all(|byte| byte.is_ascii_digit()) {
            win_api::show_error(
                "Установка MINT Browser",
                "Сервер вернул некорректный номер Chromium revision.",
            );
            return;
        }
        let download_url = format!("{}/{}/chrome-win.zip", SNAPSHOT_BASE_URL, rev);
        if let Err(error) = validate_chromium_download_url(&download_url) {
            win_api::show_error("Установка MINT Browser", &error);
            return;
        }

        println!("[2/3] Загрузка: {}", download_url);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_zip = env::temp_dir().join(format!(
            "mint-chromium-{}-{}.zip",
            std::process::id(),
            nonce
        ));
        if let Err(e) = download_file(&download_url, &temp_zip) {
            win_api::show_error("Установка MINT Browser", &e);
            return;
        }

        println!("[3/3] Распаковка Chromium во временный каталог...");
        if let Err(error) = fs::create_dir_all(&runtime_dir) {
            let _ = fs::remove_file(&temp_zip);
            win_api::show_error(
                "Установка MINT Browser",
                &format!("Не удалось создать runtime: {}", error),
            );
            return;
        }
        let staging_root =
            runtime_dir.join(format!(".chrome-staging-{}-{}", std::process::id(), nonce));
        if let Err(error) = extract_zip(&temp_zip, &staging_root) {
            let _ = fs::remove_file(&temp_zip);
            let _ = fs::remove_dir_all(&staging_root);
            win_api::show_error("Установка MINT Browser", &error);
            return;
        }
        let _ = fs::remove_file(&temp_zip);
        if !staging_root.join("chrome-win").join("chrome.exe").is_file() {
            let _ = fs::remove_dir_all(&staging_root);
            win_api::show_error(
                "Установка MINT Browser",
                "В архиве отсутствует ожидаемый chrome-win/chrome.exe.",
            );
            return;
        }

        let staged_chrome = staging_root.join("chrome-win");
        trim_chromium_bloat(&staged_chrome);
        if let Err(error) = activate_chromium_snapshot(&staging_root, &chrome_dir) {
            let _ = fs::remove_dir_all(&staging_root);
            win_api::show_error("Установка MINT Browser", &error);
            return;
        }
        println!("[OK] Вырезаны лишние локали, PrivacySandbox, MEIPreload и сервисы отчётов");
    } else {
        println!("[OK] Движок уже установлен: {}", chrome_exe.display());
    }

    println!("Загрузка базы блокировщика рекламы...");
    let adblock_path = target_dir.join("adblock.txt");
    match adblock::download_adblock_list(&adblock_path) {
        Ok(cnt) => println!("[OK] Загружено {} рекламных доменов в adblock.txt", cnt),
        Err(e) => println!(
            "[WARN] База рекламы не скачана (будет использован встроенный список): {}",
            e
        ),
    }

    println!("Применение политик отключения телеметрии и слежки...");
    win_api::apply_anti_telemetry_policies();

    win_api::register_default_browser(&launcher_dst);
    println!("[OK] Браузер зарегистрирован в системе Windows (можно выбрать по умолчанию)");

    println!("Создание ярлыков...");
    if let Some(desktop) = win_api::desktop_dir() {
        if let Err(e) = create_shortcut(&launcher_dst, &desktop.join("MINT Browser.lnk")) {
            win_api::show_error("Установка MINT Browser", &e);
            return;
        }
    }
    if let Some(programs) = win_api::start_menu_programs_dir() {
        if let Err(e) = create_shortcut(&launcher_dst, &programs.join("MINT Browser.lnk")) {
            win_api::show_error("Установка MINT Browser", &e);
            return;
        }
    }

    println!("[ГОТОВО] MINT Browser установлен!");
    let _ = Command::new(&launcher_dst).spawn();
    win_api::show_info(
        "MINT Browser",
        "Установка завершена! Телеметрия отключена, ярлыки созданы на Рабочем столе и в меню Пуск.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_download_url_is_pinned_to_expected_https_bucket_path() {
        assert!(validate_chromium_download_url(
            "https://storage.googleapis.com/chromium-browser-snapshots/Win_x64/123/chrome-win.zip"
        )
        .is_ok());
        assert!(validate_chromium_download_url(
            "http://storage.googleapis.com/chromium-browser-snapshots/Win_x64/123/chrome-win.zip"
        )
        .is_err());
        assert!(validate_chromium_download_url(
            "https://example.com/chromium-browser-snapshots/Win_x64/123/chrome-win.zip"
        )
        .is_err());
        assert!(validate_chromium_download_url(
            "https://storage.googleapis.com/other/123/chrome-win.zip"
        )
        .is_err());
        assert!(validate_chromium_download_url("https://user@storage.googleapis.com/chromium-browser-snapshots/Win_x64/123/chrome-win.zip").is_err());
    }

    #[test]
    fn snapshot_activation_keeps_old_engine_until_new_engine_is_valid() {
        let root = env::temp_dir().join(format!("mint-snapshot-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let runtime = root.join("runtime");
        let old_engine = runtime.join("chrome-win64");
        let staging = runtime.join(".staging");
        fs::create_dir_all(&old_engine).unwrap();
        fs::write(old_engine.join("chrome.exe"), b"old").unwrap();

        assert!(activate_chromium_snapshot(&staging, &old_engine).is_err());
        assert_eq!(fs::read(old_engine.join("chrome.exe")).unwrap(), b"old");

        fs::create_dir_all(staging.join("chrome-win")).unwrap();
        fs::write(staging.join("chrome-win").join("chrome.exe"), b"new").unwrap();
        activate_chromium_snapshot(&staging, &old_engine).unwrap();
        assert_eq!(fs::read(old_engine.join("chrome.exe")).unwrap(), b"new");
        assert!(!staging.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chromium_revision_must_be_numeric() {
        assert!("12345678".bytes().all(|byte| byte.is_ascii_digit()));
        assert!(!"../../bad".bytes().all(|byte| byte.is_ascii_digit()));
    }

    #[test]
    fn test_extract_win64_url() {
        let sample = r#"{"channels":{"Stable":{"version":"140.0.0.0","downloads":{"chrome":[{"platform":"linux64","url":"https://example.com/linux.zip"},{"platform":"win64","url":"https://storage.googleapis.com/chrome-for-testing-public/140.0.0.0/win64/chrome-win64.zip"}]}}}}"#;
        assert_eq!(
            extract_win64_chrome_url(sample).as_deref(),
            Some("https://storage.googleapis.com/chrome-for-testing-public/140.0.0.0/win64/chrome-win64.zip")
        );
    }
}
