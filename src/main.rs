#![windows_subsystem = "windows"]

mod adblock;
mod dns;
mod profile;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

#[cfg(windows)]
mod win_msg {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: isize, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }

    pub fn show_info(title: &str, message: &str) {
        let t: Vec<u16> = OsStr::new(title).encode_wide().chain(Some(0)).collect();
        let m: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(0, m.as_ptr(), t.as_ptr(), 0x0000_0040);
        }
    }

    pub fn show_error(title: &str, message: &str) {
        let t: Vec<u16> = OsStr::new(title).encode_wide().chain(Some(0)).collect();
        let m: Vec<u16> = OsStr::new(message).encode_wide().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(0, m.as_ptr(), t.as_ptr(), 0x0000_0010);
        }
    }
}

#[cfg(not(windows))]
mod win_msg {
    pub fn show_info(title: &str, message: &str) {
        println!("{}: {}", title, message);
    }
    pub fn show_error(title: &str, message: &str) {
        eprintln!("{}: {}", title, message);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdblockMode {
    Off,
    Dns,
    Proxy,
    Dnr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryPolicy {
    Off,
    Balanced,
    Minimal,
}

impl MemoryPolicy {
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Balanced => "balanced",
            Self::Minimal => "minimal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryTarget {
    Low,
    Standard,
    /// Более агрессивные пороги выгрузки неактивных вкладок, чем Low.
    /// Не включается по умолчанию: пригоден для 2–4 ГБ ОЗУ, где сайты
    /// важнее держать свёрнутыми чаще. Пользователь включает это явно.
    Aggressive,
}

impl MemoryTarget {
    fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Standard => "standard",
            Self::Aggressive => "aggressive",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    portable: bool,
    profile: String,
    renderer_limit: u32,
    process_per_site: bool,
    v8_heap_mb: u32,
    disk_cache_mb: u32,
    media_cache_mb: u32,
    ultra_low_ram: bool,
    /// Максимальная экономия RAM ценой безопасности и стабильности:
    /// отключает песочницу процессов и изоляцию сайтов (Site Isolation),
    /// сводит все вкладки в один процесс. См. комментарий у места применения.
    extreme_low_ram_unsafe: bool,
    block_google_telemetry: bool,
    adblock_mode: AdblockMode,
    memory_policy: MemoryPolicy,
    memory_target: MemoryTarget,
    tab_idle_minutes: u64,
    memory_check_minutes: u64,
    custom_newtab: bool,
    dns_server: String,
    dns_only_sites: Vec<String>,
    extra_flags: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            portable: false,
            profile: "Default".to_string(),
            // 0 = оставить управление Chromium: не навязывать глобальные лимиты без профиля нагрузки.
            renderer_limit: 0,
            process_per_site: false,
            v8_heap_mb: 0,
            disk_cache_mb: 0,
            media_cache_mb: 0,
            ultra_low_ram: false,
            extreme_low_ram_unsafe: false,
            block_google_telemetry: true,
            adblock_mode: AdblockMode::Dnr,
            memory_policy: MemoryPolicy::Balanced,
            memory_target: MemoryTarget::Low,
            tab_idle_minutes: 20,
            memory_check_minutes: 3,
            custom_newtab: true,
            dns_server: "1.1.1.1".to_string(),
            dns_only_sites: Vec::new(),
            extra_flags: Vec::new(),
        }
    }
}

#[inline]
fn parse_bool(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn validate_profile_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Имя профиля не может быть пустым.".to_string());
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err(format!("Недопустимое имя профиля '{}'", trimmed));
    }
    Ok(trimmed.to_string())
}

fn apply_ini_str(cfg: &mut Config, content: &str) -> Result<(), String> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with(';')
            || line.starts_with('[')
        {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "portable" => {
                if let Some(b) = parse_bool(val) {
                    cfg.portable = b;
                }
            }
            "profile" => {
                if !val.is_empty() {
                    cfg.profile = validate_profile_name(val)?;
                }
            }
            "renderer_limit" => {
                if let Ok(n) = val.parse::<u32>() {
                    cfg.renderer_limit = n.clamp(0, 32);
                }
            }
            "process_per_site" => {
                if let Some(b) = parse_bool(val) {
                    cfg.process_per_site = b;
                }
            }
            "v8_heap_mb" => {
                if let Ok(n) = val.parse::<u32>() {
                    cfg.v8_heap_mb = if n == 0 { 0 } else { n.clamp(64, 4096) };
                }
            }
            "disk_cache_mb" => {
                if let Ok(n) = val.parse::<u32>() {
                    cfg.disk_cache_mb = if n == 0 { 0 } else { n.clamp(10, 2048) };
                }
            }
            "media_cache_mb" => {
                if let Ok(n) = val.parse::<u32>() {
                    cfg.media_cache_mb = if n == 0 { 0 } else { n.clamp(5, 1024) };
                }
            }
            "ultra_low_ram" => {
                if let Some(b) = parse_bool(val) {
                    cfg.ultra_low_ram = b;
                }
            }
            "extreme_low_ram_unsafe" => {
                if let Some(b) = parse_bool(val) {
                    cfg.extreme_low_ram_unsafe = b;
                }
            }
            "block_google_telemetry" => {
                if let Some(b) = parse_bool(val) {
                    cfg.block_google_telemetry = b;
                }
            }
            "adblock_mode" => match val.to_ascii_lowercase().as_str() {
                "off" | "false" | "0" => cfg.adblock_mode = AdblockMode::Off,
                "dnr" | "rules" => cfg.adblock_mode = AdblockMode::Dnr,
                "dns" | "fast" => cfg.adblock_mode = AdblockMode::Dns,
                "proxy" | "full" => cfg.adblock_mode = AdblockMode::Proxy,
                _ => {}
            },
            "memory_policy" => match val.to_ascii_lowercase().as_str() {
                "off" | "disabled" => cfg.memory_policy = MemoryPolicy::Off,
                "balanced" => cfg.memory_policy = MemoryPolicy::Balanced,
                "minimal" => cfg.memory_policy = MemoryPolicy::Minimal,
                _ => {}
            },
            "memory_target" => match val.to_ascii_lowercase().as_str() {
                "low" => cfg.memory_target = MemoryTarget::Low,
                "standard" | "normal" => cfg.memory_target = MemoryTarget::Standard,
                "aggressive" => cfg.memory_target = MemoryTarget::Aggressive,
                _ => {}
            },
            "tab_idle_minutes" => {
                if let Ok(n) = val.parse::<u64>() {
                    cfg.tab_idle_minutes = n.clamp(5, 180);
                }
            }
            "memory_check_minutes" => {
                if let Ok(n) = val.parse::<u64>() {
                    cfg.memory_check_minutes = n.clamp(1, 15);
                }
            }
            "custom_newtab" => {
                if let Some(b) = parse_bool(val) {
                    cfg.custom_newtab = b;
                }
            }
            "dns_server" => {
                if !val.is_empty() {
                    cfg.dns_server = val.to_string();
                }
            }
            "dns_only_sites" => {
                let mut seen = HashSet::new();
                cfg.dns_only_sites = val
                    .split([',', ';', ' '])
                    .map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase())
                    .filter(|s| {
                        s.len() <= 253
                            && s.is_ascii()
                            && s.contains('.')
                            && !s.starts_with('.')
                            && !s.ends_with('.')
                            && !s.contains('/')
                            && !s.contains(':')
                            && seen.insert(s.clone())
                    })
                    .take(32)
                    .collect();
            }
            "extra_flags" => {
                cfg.extra_flags = val.split_whitespace().map(|s| s.to_string()).collect();
            }
            _ => {}
        }
    }
    Ok(())
}

fn load_config(exe_dir: &Path) -> Result<Config, String> {
    let mut cfg = Config::default();

    if exe_dir.join("portable.flag").is_file() || exe_dir.join("mint-portable.txt").is_file() {
        cfg.portable = true;
    }

    let profile_txt = exe_dir.join("profile-directory.txt");
    if profile_txt.is_file() {
        let raw = fs::read_to_string(&profile_txt)
            .map_err(|e| format!("Не удалось прочитать {}: {}", profile_txt.display(), e))?;
        if !raw.trim().is_empty() {
            cfg.profile = validate_profile_name(&raw)?;
        }
    }

    let ini_path = exe_dir.join("mint.ini");
    if ini_path.is_file() {
        let raw = fs::read_to_string(&ini_path)
            .map_err(|e| format!("Не удалось прочитать {}: {}", ini_path.display(), e))?;
        apply_ini_str(&mut cfg, &raw)?;
    }

    Ok(cfg)
}

fn find_chromium(exe_dir: &Path) -> Option<PathBuf> {
    let local_candidates = [
        "runtime\\chrome-win64\\chrome.exe",
        "chrome-win64\\chrome.exe",
        "chrome\\chrome.exe",
        "chromium\\chrome.exe",
    ];
    for rel in local_candidates {
        let p = exe_dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
        let mint_runtime = PathBuf::from(&local_app_data)
            .join("MINTbrowser")
            .join("runtime")
            .join("chrome-win64")
            .join("chrome.exe");
        if mint_runtime.is_file() {
            return Some(mint_runtime);
        }
    }

    let env_paths = [
        ("LOCALAPPDATA", "Chromium\\Application\\chrome.exe"),
        ("LOCALAPPDATA", "Google\\Chrome\\Application\\chrome.exe"),
        ("PROGRAMFILES", "Chromium\\Application\\chrome.exe"),
        ("PROGRAMFILES", "Google\\Chrome\\Application\\chrome.exe"),
        ("PROGRAMFILES(X86)", "Chromium\\Application\\chrome.exe"),
        (
            "PROGRAMFILES(X86)",
            "Google\\Chrome\\Application\\chrome.exe",
        ),
    ];
    for (var, rel) in env_paths {
        if let Ok(base) = env::var(var) {
            let p = PathBuf::from(base).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    None
}

fn resolve_user_data_dir(exe_dir: &Path, portable: bool) -> Result<PathBuf, String> {
    if portable {
        return Ok(exe_dir.join("MINTbrowser-data"));
    }

    if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
        return Ok(PathBuf::from(local_app_data)
            .join("MINTbrowser")
            .join("User Data"));
    }
    if let Ok(user_profile) = env::var("USERPROFILE") {
        return Ok(PathBuf::from(user_profile)
            .join("AppData")
            .join("Local")
            .join("MINTbrowser")
            .join("User Data"));
    }

    Err("Windows не передал LOCALAPPDATA/USERPROFILE.".to_string())
}

fn adblock_list_path(exe_dir: &Path, portable: bool) -> PathBuf {
    if portable {
        exe_dir.join("adblock.txt")
    } else if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
        PathBuf::from(local_app_data)
            .join("MINTbrowser")
            .join("adblock.txt")
    } else {
        exe_dir.join("adblock.txt")
    }
}

const DEFAULT_LOCAL_STATE: &str = r#"{"browser":{"check_default_browser":false,"enabled_labs_experiments":[]},"user_experience_metrics":{"reporting_enabled":false},"background_mode":{"enabled":false},"hardware_acceleration_mode_enabled":true,"dns_over_https":{"mode":"off"}}"#;

const DEFAULT_PREFERENCES: &str = r#"{"homepage":"https://www.google.com","homepage_is_newtabpage":false,"browser":{"show_home_button":true,"check_default_browser":false},"bookmark_bar":{"show_apps_shortcut":false},"distribution":{"import_bookmarks":false,"import_history":false,"import_search_engine":false,"make_chrome_default":false,"skip_first_run_ui":true,"suppress_first_run_bubble":true},"alternate_error_pages":{"enabled":false},"autofill":{"profile_enabled":false,"credit_card_enabled":false},"credentials_enable_service":false,"intl":{"accept_languages":"ru,ru-RU,en-US,en"},"net":{"network_prediction_options":2},"payments":{"can_make_payment_enabled":false},"shopping_list":{"enabled":false},"spellcheck":{"dictionaries":[],"use_spelling_service":false},"profile":{"default_content_setting_values":{"notifications":2,"geolocation":2,"background_sync":2,"media_stream_mic":2,"media_stream_camera":2},"password_manager_enabled":false},"safebrowsing":{"enabled":true,"scout_reporting_enabled":false},"search":{"suggest_enabled":true,"instant_enabled":false},"translate":{"enabled":true},"ntp":{"hide_default_top_sites":true},"signin":{"allowed":false},"sync":{"requested":false},"privacy_sandbox":{"m1":{"topics_enabled":false,"fledge_enabled":false,"ad_measurement_enabled":false}},"performance_tuning":{"high_efficiency_mode":{"state":1}},"default_search_provider_data":{"template_url_data":{"keyword":"google.com","short_name":"Google","url":"https://www.google.com/search?q={searchTerms}","suggestions_url":"https://www.google.com/complete/search?client=chrome&q={searchTerms}","favicon_url":"https://www.google.com/favicon.ico","safe_for_autoreplace":true,"is_active":1}}}"#;

const MINT_NEWTAB_HTML: &str = r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><title>MINT</title><style>body{margin:0;height:100vh;display:flex;align-items:center;justify-content:center;background:#0f1412;color:#e6f4ee;font-family:system-ui,-apple-system,sans-serif}main{width:min(560px,90vw);text-align:center}h1{font-size:38px;letter-spacing:4px;margin:0 0 22px;color:#5eead4;font-weight:700}form{display:flex;gap:8px}input{flex:1;padding:13px 16px;border-radius:12px;border:1px solid #23352f;background:#161e1b;color:#e6f4ee;font-size:15px;outline:none}input:focus{border-color:#5eead4}button{padding:0 20px;border-radius:12px;border:0;background:#2dd4bf;color:#08201b;font-weight:600;cursor:pointer;font-size:15px}.links{margin-top:20px;display:flex;justify-content:center;gap:14px;flex-wrap:wrap}.links a{color:#94b8ad;text-decoration:none;font-size:13px;padding:6px 12px;border-radius:8px;background:#161e1b;border:1px solid #1f2e29}.links a:hover{color:#5eead4;border-color:#2dd4bf}</style></head><body><main><h1>MINT</h1><form action="https://www.google.com/search" method="get"><input name="q" placeholder="Поиск в Google или введите запрос..." autofocus><button type="submit">Найти</button></form><div class="links"><a href="https://www.google.com">Google</a><a href="https://www.youtube.com">YouTube</a><a href="https://github.com">GitHub</a><a href="https://web.telegram.org">Telegram</a></div></main></body></html>"#;

// Не удаляем каталоги профиля при каждом запуске. Chromium сам управляет
// кэшами, Crashpad и локальными компонентами; принудительное удаление на старте
// создаёт лишний I/O и может сбрасывать полезные данные между сессиями.

/// Правила DNR можно не пересобирать, если они новее списка и исключений и собраны этой версией.
fn dnr_rules_up_to_date(list: &Path, allow: &Path, rules: &Path) -> bool {
    let Ok(rules_meta) = fs::metadata(rules) else {
        return false;
    };
    if rules_meta.len() == 0 {
        return false;
    }
    let Ok(rules_time) = rules_meta.modified() else {
        return false;
    };
    let stamp_ok = fs::read_to_string(rules.with_extension("version"))
        .map(|v| v.trim() == env!("CARGO_PKG_VERSION"))
        .unwrap_or(false);
    if !stamp_ok {
        return false;
    }
    let newer = |p: &Path| {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .map(|t| t > rules_time)
            .unwrap_or(false)
    };
    !newer(list) && !newer(allow)
}

fn ensure_custom_newtab(user_data_dir: &Path) -> Option<String> {
    let html_path = user_data_dir.join("mint-newtab.html");
    if !html_path.is_file() {
        fs::write(&html_path, MINT_NEWTAB_HTML).ok()?;
    }
    let normalized = html_path.to_string_lossy().replace('\\', "/");
    Some(format!("file:///{}", normalized.trim_start_matches('/')))
}

fn build_selective_dns_rules(dns_server: &str, sites: &[String]) -> Option<String> {
    if sites.is_empty() {
        return None;
    }

    // DNS-запросы независимы. Обрабатываем максимум 8 доменов параллельно,
    // чтобы таймаут одного домена не задерживал всю конфигурацию последовательно.
    let mut parts = Vec::with_capacity(sites.len() * 2);
    for chunk in sites.chunks(8) {
        let resolved = thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .cloned()
                .map(|site| {
                    let server = dns_server.to_string();
                    scope.spawn(move || {
                        let ip = dns::resolve_a_via_dns(&site, &server);
                        let www_ip = if !site.starts_with("www.") {
                            dns::resolve_a_via_dns(&format!("www.{}", site), &server)
                        } else {
                            None
                        };
                        (site, ip, www_ip)
                    })
                })
                .collect();

            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect::<Vec<_>>()
        });

        for (site, ip, www_ip) in resolved {
            if let Some(ip) = ip {
                parts.push(format!("MAP {} {}", site, ip));
            }
            if let Some(ip) = www_ip {
                parts.push(format!("MAP www.{} {}", site, ip));
            }
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(","))
    }
}

#[cfg(windows)]
fn apply_windows_policies() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_WRITE: u32 = 0x20006;
    const REG_DWORD: u32 = 4;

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
        fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    let to_wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain(Some(0)).collect() };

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

    for subkey in [
        "Software\\Policies\\Chromium",
        "Software\\Policies\\Google\\Chrome",
    ] {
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
            return Err(format!(
                "Не удалось открыть реестр для политики {} (код {})",
                subkey, res
            ));
        }
        for (name, val) in policies {
            let name_w = to_wide(name);
            let bytes = val.to_le_bytes();
            let set_result =
                unsafe { RegSetValueExW(hkey, name_w.as_ptr(), 0, REG_DWORD, bytes.as_ptr(), 4) };
            if set_result != 0 {
                unsafe {
                    RegCloseKey(hkey);
                }
                return Err(format!(
                    "Не удалось установить политику {} (код {})",
                    name, set_result
                ));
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
    Ok(())
}

#[cfg(not(windows))]
fn apply_windows_policies() -> Result<(), String> {
    Ok(())
}

fn init_profile_if_needed(user_data_dir: &Path, profile_name: &str) -> Result<(), String> {
    let backup_root = user_data_dir.join("MINT-profile-backups");
    let backup = profile::migrate_profile_if_needed(
        user_data_dir,
        profile_name,
        DEFAULT_LOCAL_STATE.as_bytes(),
        DEFAULT_PREFERENCES.as_bytes(),
        &backup_root,
    )?;
    if let Some(path) = backup {
        let _ = fs::write(
            user_data_dir.join("mint-profile-last-backup.txt"),
            format!("{}\n", path.display()),
        );
    }
    let _ = apply_windows_policies(); // Политики необязательны: отказ реестра не блокирует запуск.
    Ok(())
}

fn collect_extensions(exe_dir: &Path) -> Option<String> {
    let candidates = [
        exe_dir.join("extension").join("mint-translate"),
        exe_dir.join("theme-mint"),
    ];
    let mut loaded = Vec::new();
    for dir in candidates {
        if dir.join("manifest.json").is_file() {
            loaded.push(dir.to_string_lossy().into_owned());
        }
    }
    if loaded.is_empty() {
        None
    } else {
        Some(loaded.join(","))
    }
}

#[inline]
fn is_url_like(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("chrome://")
        || lower.starts_with("chrome-extension://")
        || lower.starts_with("file://")
        || lower.starts_with("edge://")
        || lower.starts_with("about:")
        || lower.starts_with("view-source:")
}

fn url_encode_query(q: &str) -> String {
    let mut out = String::with_capacity(q.len() * 2);
    for b in q.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                let hi = (b >> 4) & 0xF;
                let lo = b & 0xF;
                out.push(
                    char::from_digit(hi as u32, 16)
                        .unwrap()
                        .to_ascii_uppercase(),
                );
                out.push(
                    char::from_digit(lo as u32, 16)
                        .unwrap()
                        .to_ascii_uppercase(),
                );
            }
        }
    }
    out
}

#[inline]
fn build_target_arg(arg: &str) -> String {
    if is_url_like(arg) {
        arg.to_string()
    } else if arg.contains('.') && !arg.contains(' ') {
        format!("https://{}", arg)
    } else {
        format!("https://www.google.com/search?q={}", url_encode_query(arg))
    }
}

fn main() {
    let exe_path = match env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            win_msg::show_error(
                "MINT Браузер",
                &format!("Не удалось определить путь exe: {}", e),
            );
            return;
        }
    };

    let exe_dir = match exe_path.parent() {
        Some(d) => d,
        None => {
            win_msg::show_error("MINT Браузер", "Не удалось определить папку приложения.");
            return;
        }
    };

    let mut cfg = match load_config(exe_dir) {
        Ok(c) => c,
        Err(e) => {
            win_msg::show_error("MINT Браузер", &e);
            return;
        }
    };

    let mut mint_debug = false;
    let mut update_adblock = false;
    let mut passthrough_flags: Vec<String> = Vec::new();
    let mut targets: Vec<String> = Vec::new();

    let mut raw_args = env::args().skip(1);
    while let Some(arg) = raw_args.next() {
        if arg == "--mint-debug" {
            mint_debug = true;
        } else if arg == "--ultra-low-ram" {
            cfg.ultra_low_ram = true;
        } else if arg == "--adblock-proxy" {
            cfg.adblock_mode = AdblockMode::Proxy;
        } else if arg == "--no-adblock" {
            cfg.adblock_mode = AdblockMode::Off;
        } else if arg == "--update-adblock" {
            update_adblock = true;
        } else if let Some(val) = arg.strip_prefix("--profile=") {
            match validate_profile_name(val) {
                Ok(p) => cfg.profile = p,
                Err(e) => {
                    win_msg::show_error("MINT Браузер", &e);
                    return;
                }
            }
        } else if arg == "--profile" {
            match raw_args.next() {
                Some(val) => match validate_profile_name(&val) {
                    Ok(p) => cfg.profile = p,
                    Err(e) => {
                        win_msg::show_error("MINT Браузер", &e);
                        return;
                    }
                },
                None => {
                    win_msg::show_error("MINT Браузер", "Не указано имя профиля после --profile.");
                    return;
                }
            }
        } else if arg.starts_with("--") {
            passthrough_flags.push(arg);
        } else {
            targets.push(build_target_arg(&arg));
        }
    }

    let list_path = adblock_list_path(exe_dir, cfg.portable);
    if update_adblock {
        match adblock::download_adblock_list(&list_path) {
            Ok(count) => win_msg::show_info(
                "MINT Браузер",
                &format!("База блокировщика рекламы обновлена ({} доменов).", count),
            ),
            Err(e) => win_msg::show_error("MINT Браузер", &e),
        }
        return;
    }

    // scripts/migrate-chrome-profile.ps1 клонирует зашифрованные Login Data/Cookies
    // из установленного Google Chrome. Начиная с Chrome ~127 эти секреты шифруются
    // Application-Bound Encryption — ключ привязан к конкретному подписанному
    // chrome.exe (через elevation_service), а не только к учётной записи Windows.
    // Если MINT запустит СВОЙ chrome.exe (другая подпись) поверх такого профиля,
    // пароли и куки Chrome просто не расшифруются — сайты не будут видеть вход.
    // Поэтому при full-chrome-profile-cloned.flag используем записанный скриптом
    // путь к исходному chrome.exe вместо обычного поиска движка.
    let cloned_chrome_marker = exe_dir.join("full-chrome-profile-cloned.flag");
    let chrome_exe_override = if cloned_chrome_marker.is_file() {
        fs::read_to_string(exe_dir.join("chrome-executable.txt"))
            .ok()
            .map(|s| PathBuf::from(s.trim()))
            .filter(|p| p.is_file())
    } else {
        None
    };

    let chrome_exe = match chrome_exe_override.or_else(|| find_chromium(exe_dir)) {
        Some(p) => p,
        None => {
            let msg = if cloned_chrome_marker.is_file() {
                "Профиль перенесён из Google Chrome, но исходный chrome.exe из chrome-executable.txt не найден. Переустановите Google Chrome или перенесите профиль заново."
            } else {
                "Не найден Chromium. Запустите mint-setup.exe для установки движка или установите Chrome."
            };
            win_msg::show_error("MINT Браузер", msg);
            return;
        }
    };

    let user_data_dir = match resolve_user_data_dir(exe_dir, cfg.portable) {
        Ok(d) => d,
        Err(e) => {
            win_msg::show_error("MINT Браузер", &e);
            return;
        }
    };

    if let Err(e) = init_profile_if_needed(&user_data_dir, &cfg.profile) {
        win_msg::show_error("MINT Браузер", &e);
        return;
    }

    let mut args: Vec<String> = Vec::with_capacity(48);
    args.push(format!("--user-data-dir={}", user_data_dir.display()));

    // Разовое восстановление последней сессии Chrome после полного переноса профиля.
    // Маркер потребляется один раз и удаляется, иначе каждый следующий запуск MINT
    // тоже тянул бы старую сессию Chrome вместо своей собственной.
    let restore_session_marker = exe_dir.join("restore-last-session.once");
    if restore_session_marker.is_file() {
        args.push("--restore-last-session".into());
        let _ = fs::remove_file(&restore_session_marker);
    }
    args.push(format!("--profile-directory={}", cfg.profile));
    args.extend([
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--no-experiments".into(),
        "--disable-background-mode".into(),
        "--disable-breakpad".into(),
        "--disable-logging".into(),
        "--no-service-autorun".into(),
        "--no-pings".into(),
        "--disable-default-apps".into(),
        "--disable-domain-reliability".into(),
        "--disable-sync".into(),
        "--wm-window-animations-disabled".into(),
        "--lang=ru".into(),
        "--new-window".into(),
        "--window-name=MINT".into(),
        // Эти флаги не трогают рендеринг, изоляцию сайтов или BFCache — они
        // отключают фоновую загрузку и выполнение моделей подсказок/рекомендаций
        // (Optimization Guide, лента предложений), которые Chromium иначе
        // держит в памяти браузерного процесса даже без явного использования.
        "--disable-component-update".into(),
    ]);

    // Chromium учитывает только последний переданный --disable-features, поэтому
    // все отключаемые функции собираются в одну строку, а не в несколько флагов:
    // раньше ultra_low_ram добавлял свой --disable-features отдельным аргументом
    // и тем самым перезаписывал бы базовый набор ниже.
    let mut disabled_features: Vec<&str> = vec![
        "OptimizationGuideModelDownloading",
        "OptimizationHints",
        "OptimizationTargetPrediction",
        "InterestFeedContentSuggestions",
        "HappinessTrackingSurveysForDesktop",
        // Chromium заранее запускает один «запасной» renderer-процесс в ожидании
        // следующей новой вкладки/сайта — это ускоряет первый переход, но держит
        // лишний процесс (обычно десятки МБ) в памяти постоянно, даже без открытых
        // лишних вкладок. Отключение не трогает изоляцию уже открытых сайтов.
        "SpareRendererForSitePerProcess",
        // Миниатюры вкладок для карточки при наведении на таб: чисто визуальная
        // функция, никак не влияющая на сами страницы, но Chromium держит их
        // отрендеренные превью в памяти браузерного процесса.
        "TabHoverCardImages",
    ];

    // По умолчанию не ограничиваем число renderer-процессов, V8 heap и кэши:
    // внутренние эвристики Chromium лучше учитывают изоляцию сайтов и реальные сайты.
    // Значения > 0 оставлены как явные экспертные overrides в mint.ini.
    if cfg.renderer_limit > 0 {
        args.push(format!("--renderer-process-limit={}", cfg.renderer_limit));
    }
    if cfg.process_per_site {
        // Chromium groups same-site pages in one renderer. This can save RAM,
        // but increases shared failure/resource contention between those pages.
        args.push("--process-per-site".into());
    }
    if cfg.v8_heap_mb > 0 {
        args.push(format!(
            "--js-flags=--max-old-space-size={}",
            cfg.v8_heap_mb
        ));
    }
    if cfg.disk_cache_mb > 0 {
        args.push(format!(
            "--disk-cache-size={}",
            cfg.disk_cache_mb as u64 * 1024 * 1024
        ));
    }
    if cfg.media_cache_mb > 0 {
        args.push(format!(
            "--media-cache-size={}",
            cfg.media_cache_mb as u64 * 1024 * 1024
        ));
    }

    // Режим низкой памяти включает ограничения только по явному запросу.
    // Site Isolation, Safe Browsing, BFCache в обычном режиме и процессная
    // архитектура Chromium не ослабляются ради небольшой экономии RAM.
    if cfg.ultra_low_ram {
        args.push("--enable-low-end-device-mode".into());
        args.push("--aggressive-cache-discard".into());
        disabled_features.extend([
            "BackForwardCache",
            "Prerender2",
            "SpeculativeServiceWorkerWarmUp",
        ]);
    }

    // ============================================================================
    // extreme_low_ram_unsafe: максимум экономии RAM, который вообще можно выжать
    // флагами командной строки Chromium. ЭТО НЕ "ещё один уровень ultra_low_ram" —
    // это снятие архитектурных защит браузера, а не просто тюнинг кэшей. Коротко:
    //
    //   --no-sandbox
    //     Полностью отключает OS-песочницу renderer- и GPU-процессов. Обычно это
    //     главный барьер между JavaScript вредоносной страницы и остальной системой.
    //     Без неё эксплойт в renderer-процессе получает те же права, что и сам MINT.
    //
    //   --single-process
    //     Сводит browser-процесс, GPU и ВСЕ renderer'ы (все вкладки) в один
    //     процесс ОС. Экономит сотни МБ на оверхеде межпроцессного взаимодействия
    //     и дублирования library/heap на процесс, но: (1) это делает --no-sandbox
    //     бессмысленно-обязательным, так как отдельных процессов для песочницы
    //     больше нет; (2) падение рендера ЛЮБОЙ вкладки обычно убивает весь браузер
    //     со всеми вкладками сразу; (3) часть Chromium (GPU-процесс, некоторые
    //     video/WebRTC пути) рассчитана на multi-process и может не работать
    //     корректно в --single-process на актуальных сборках.
    //
    //   --disable-features=IsolateOrigins,site-per-process (здесь добавлено
    //     в disabled_features ниже) отключает Site Isolation — защиту от Spectre/
    //     Meltdown-класса атак, при которой разные сайты физически не делят
    //     процесс и не могут читать память друг друга через side-channel. Это
    //     даёт реальную экономию RAM, но прямо убирает защиту от одного из
    //     немногих эксплуатируемых на практике аппаратных классов уязвимостей.
    //
    //   --renderer-process-limit=1 — форсирует один renderer-процесс вообще на
    //     все вкладки одновременно, даже без --single-process. В сочетании с
    //     отключённой Site Isolation это означает, что скрипт одного сайта в
    //     худшем случае технически делит адресное пространство процесса со
    //     скриптами всех остальных открытых вкладок.
    //
    //   --js-flags=--max-old-space-size=96 — агрессивно режет V8 heap. Тяжёлые
    //     SPA (почта, таблицы, редакторы) с заметной вероятностью будут падать
    //     с OOM вместо того чтобы просто работать медленнее.
    //
    // Итог: это конфигурация для одноразового/изолированного использования
    // (например, в песочнице или виртуалке), а не для повседневного браузера
    // с банками, почтой и паролями. Никогда не включается по умолчанию —
    // только явной строкой extreme_low_ram_unsafe = true в mint.ini.
    // ============================================================================
    if cfg.extreme_low_ram_unsafe {
        args.push("--no-sandbox".into());
        args.push("--single-process".into());
        args.push("--renderer-process-limit=1".into());
        args.push("--disable-gpu".into());
        args.push("--disable-gpu-compositing".into());
        args.push("--disable-dev-shm-usage".into());
        args.push("--js-flags=--max-old-space-size=96 --lite-mode".into());
        args.push("--disk-cache-size=1048576".into());
        args.push("--media-cache-size=1048576".into());
        disabled_features.extend([
            "IsolateOrigins",
            "site-per-process",
            "BackForwardCache",
            "Prerender2",
            "SpeculativeServiceWorkerWarmUp",
            "CalculateNativeWinOcclusion",
        ]);
    }

    args.push(format!(
        "--disable-features={}",
        disabled_features.join(",")
    ));

    let selective_dns = build_selective_dns_rules(&cfg.dns_server, &cfg.dns_only_sites);
    let mut proxy_guard = None;
    let extension_dir = exe_dir.join("extension").join("mint-translate");
    let rules_path = extension_dir.join("adblock-rules.json");
    let mut compiled_dnr = false;
    if cfg.adblock_mode != AdblockMode::Dnr && extension_dir.join("manifest.json").is_file() {
        // Fail closed on a stale ruleset: do not launch with old DNR rules if the
        // user explicitly selected dns/off/proxy and the rules file cannot clear.
        if let Err(error) = adblock::clear_dnr_rules(&rules_path) {
            win_msg::show_error("MINT AdBlock", &format!(
                "Не удалось очистить предыдущие DNR-правила. Браузер не запущен, чтобы не применять старую блокировку.\n{}",
                error
            ));
            return;
        }
    }
    if cfg.adblock_mode == AdblockMode::Dnr && extension_dir.join("manifest.json").is_file() {
        let allow_path = exe_dir.join("adblock-allow.txt");
        let up_to_date = dnr_rules_up_to_date(&list_path, &allow_path, &rules_path);
        let compile_result = if up_to_date {
            Ok(None)
        } else {
            adblock::compile_dnr_rules(&list_path, &allow_path, &rules_path).map(Some)
        };
        match compile_result {
            Ok(None) => {
                // Правила уже собраны из тех же файлов той же версией: пропускаем пересборку.
                compiled_dnr = true;
            }
            Ok(Some(stats)) => {
                compiled_dnr = true;
                let _ = fs::write(
                    rules_path.with_extension("version"),
                    env!("CARGO_PKG_VERSION"),
                );
                if mint_debug {
                    let _ = fs::write(exe_dir.join("mint-adblock.log"), format!(
                        "DNR compiled: blocked_domains={} allow_exceptions={} skipped_lines={} generated_rules={}\n",
                        stats.blocked_domains, stats.allow_exceptions, stats.skipped_lines, stats.generated_rules
                    ));
                }
            }
            Err(error) => {
                // Clear a stale rule set before falling back to DNS; otherwise the
                // extension could keep enforcing rules from an earlier successful run.
                if let Err(clear_error) = adblock::clear_dnr_rules(&rules_path) {
                    win_msg::show_error("MINT AdBlock", &format!(
                        "Не удалось собрать DNR и очистить старые правила. Браузер не запущен.\nПричина: {}\nОчистка: {}",
                        error, clear_error
                    ));
                    return;
                }
                win_msg::show_error(
                    "MINT AdBlock",
                    &format!(
                        "Не удалось собрать DNR-правила. Используется DNS fallback.\n{}",
                        error
                    ),
                );
            }
        }
    }

    let mut combined_rules: Option<String> = match cfg.adblock_mode {
        AdblockMode::Off => {
            adblock::build_host_resolver_rules(cfg.block_google_telemetry, false, &list_path)
        }
        AdblockMode::Dnr if compiled_dnr => {
            adblock::build_host_resolver_rules(cfg.block_google_telemetry, false, &list_path)
        }
        AdblockMode::Dnr | AdblockMode::Dns => {
            adblock::build_host_resolver_rules(cfg.block_google_telemetry, true, &list_path)
        }
        AdblockMode::Proxy => {
            let base =
                adblock::build_host_resolver_rules(cfg.block_google_telemetry, false, &list_path);
            match adblock::start_adblock_proxy(&list_path) {
                Ok((port, handle)) => {
                    args.push(format!("--proxy-server=http://127.0.0.1:{}", port));
                    args.push("--proxy-bypass-list=<-loopback>".into());
                    proxy_guard = Some(handle);
                }
                Err(e) => {
                    win_msg::show_error(
                        "MINT Браузер",
                        &format!("Не удалось запустить Rust-прокси блокировщика: {}", e),
                    );
                    return;
                }
            }
            base
        }
    };

    if let Some(sdns) = selective_dns {
        combined_rules = Some(match combined_rules {
            Some(existing) => format!("{},{}", existing, sdns),
            None => sdns,
        });
    }
    if let Some(rules) = combined_rules {
        args.push(format!("--host-resolver-rules={}", rules));
    }

    // Расширение MINT AI Translate применяет скомпилированные DNR-правила; дополнительная тема загружается при наличии.
    if let Some(theme) = collect_extensions(exe_dir) {
        args.push(format!("--load-extension={}", theme));
    }

    args.extend(cfg.extra_flags);
    args.extend(passthrough_flags);

    if targets.is_empty() {
        // При первом запуске открываем стандартную страницу Chromium, а не локальный файл MINT.
        // Маркер создаётся после первого запуска; дальше работает custom_newtab как раньше.
        let first_run_marker = user_data_dir.join("mint-first-run.done");
        let first_run = !first_run_marker.exists();
        if first_run {
            let _ = fs::write(&first_run_marker, b"1");
        }
        let local_tab = if cfg.custom_newtab && !first_run {
            ensure_custom_newtab(&user_data_dir)
        } else {
            None
        };
        args.push(local_tab.unwrap_or_else(|| "chrome://newtab".into()));
    } else {
        args.extend(targets);
    }

    if mint_debug {
        let log_body = format!(
            "chrome_exe: {}\nuser_data_dir: {}\nprofile: {}\nadblock_mode: {:?}\nargs:\n{}\n",
            chrome_exe.display(),
            user_data_dir.display(),
            cfg.profile,
            cfg.adblock_mode,
            args.join("\n")
        );
        let _ = fs::write(exe_dir.join("mint-debug.log"), log_body);
    }

    let mut cmd = Command::new(&chrome_exe);
    cmd.args(&args)
        // Эти переменные наследуются Native Messaging Host процессом Chromium.
        // Сам браузер не читает их как флаги; они задают только безопасную
        // политику Rust memory endpoint для расширения MINT.
        .env("MINT_MEMORY_POLICY", cfg.memory_policy.as_str())
        .env("MINT_MEMORY_TARGET", cfg.memory_target.as_str())
        .env("MINT_TAB_IDLE_MINUTES", cfg.tab_idle_minutes.to_string())
        .env(
            "MINT_MEMORY_CHECK_MINUTES",
            cfg.memory_check_minutes.to_string(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    match cmd.spawn() {
        Ok(mut child) => {
            if proxy_guard.is_some() {
                // В режиме proxy ждём завершения браузера, чтобы локальный Rust-прокси работал всё время сессии
                let _ = child.wait();
            }
        }
        Err(e) => {
            win_msg::show_error(
                "MINT Браузер",
                &format!("Не удалось запустить Chromium: {}", e),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config_leaves_chromium_resource_autotuning_enabled() {
        let cfg = Config::default();
        assert_eq!(cfg.renderer_limit, 0);
        assert!(!cfg.process_per_site);
        assert_eq!(cfg.v8_heap_mb, 0);
        assert_eq!(cfg.disk_cache_mb, 0);
        assert_eq!(cfg.media_cache_mb, 0);
        assert!(!cfg.ultra_low_ram);
        assert_eq!(cfg.memory_policy, MemoryPolicy::Balanced);
        assert_eq!(cfg.memory_target, MemoryTarget::Low);
        assert_eq!(cfg.tab_idle_minutes, 20);
        assert_eq!(cfg.memory_check_minutes, 3);
    }

    #[test]
    fn test_zero_means_chromium_managed_limits() {
        let mut cfg = Config::default();
        apply_ini_str(
            &mut cfg,
            "renderer_limit=0\nv8_heap_mb=0\ndisk_cache_mb=0\nmedia_cache_mb=0",
        )
        .unwrap();
        assert_eq!(cfg.renderer_limit, 0);
        assert_eq!(cfg.v8_heap_mb, 0);
        assert_eq!(cfg.disk_cache_mb, 0);
        assert_eq!(cfg.media_cache_mb, 0);
    }

    #[test]
    fn test_validate_profile_name() {
        assert_eq!(validate_profile_name("  Work  ").unwrap(), "Work");
        assert!(validate_profile_name("").is_err());
        assert!(validate_profile_name("bad/name").is_err());
        assert!(validate_profile_name("bad:name").is_err());
    }

    #[test]
    fn test_parse_ini_config() {
        let mut cfg = Config::default();
        let ini = "
            portable = true
            profile = Work
            renderer_limit = 2
            process_per_site = true
            v8_heap_mb = 192
            disk_cache_mb = 30
            media_cache_mb = 10
            ultra_low_ram = true
            extreme_low_ram_unsafe = true
            block_google_telemetry = false
            adblock_mode = proxy
            memory_policy = balanced
            memory_target = low
            tab_idle_minutes = 22
            memory_check_minutes = 4
            extra_flags = --mute-audio --force-dark-mode
        ";
        apply_ini_str(&mut cfg, ini).unwrap();
        assert!(cfg.portable);
        assert_eq!(cfg.profile, "Work");
        assert_eq!(cfg.renderer_limit, 2);
        assert!(cfg.process_per_site);
        assert_eq!(cfg.v8_heap_mb, 192);
        assert_eq!(cfg.disk_cache_mb, 30);
        assert_eq!(cfg.media_cache_mb, 10);
        assert!(cfg.ultra_low_ram);
        assert!(cfg.extreme_low_ram_unsafe);
        assert!(!cfg.block_google_telemetry);
        assert_eq!(cfg.adblock_mode, AdblockMode::Proxy);
        assert_eq!(cfg.memory_policy, MemoryPolicy::Balanced);
        assert_eq!(cfg.memory_target, MemoryTarget::Low);
        assert_eq!(cfg.tab_idle_minutes, 22);
        assert_eq!(cfg.memory_check_minutes, 4);
        assert_eq!(cfg.extra_flags, vec!["--mute-audio", "--force-dark-mode"]);
    }

    #[test]
    fn test_dns_only_sites_are_deduplicated_and_bounded() {
        let mut cfg = Config::default();
        apply_ini_str(
            &mut cfg,
            "dns_only_sites=example.com;EXAMPLE.com.;bad/path;localhost",
        )
        .unwrap();
        assert_eq!(cfg.dns_only_sites, vec!["example.com"]);
    }

    #[test]
    fn test_build_target_arg() {
        assert_eq!(
            build_target_arg("https://example.com"),
            "https://example.com"
        );
        assert_eq!(build_target_arg("example.com"), "https://example.com");
        assert_eq!(
            build_target_arg("rust lang"),
            "https://www.google.com/search?q=rust+lang"
        );
    }
}
