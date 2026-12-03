use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;
use sysinfo::System;

const ALLOWED_ORIGIN: &str = "chrome-extension://jjbceendgpegnfldahbbgkieeadgcfai/";
const MAX_NATIVE_MESSAGE: usize = 12 * 1024 * 1024;
const MAX_NATIVE_TEXT_RESPONSE: usize = 768 * 1024;

struct SecretString(String);

impl SecretString {
    fn new(value: String) -> Self {
        Self(value)
    }
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        // Best-effort zeroization of the owned UTF-8 bytes before the allocation is released.
        unsafe {
            let ptr = self.0.as_mut_ptr();
            for index in 0..self.0.len() {
                std::ptr::write_volatile(ptr.add(index), 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(windows)]
mod secure_store {
    use std::ffi::c_void;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::slice;

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const DataBlob,
            description: *const u16,
            optional_entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const DataBlob,
            description: *mut *mut u16,
            optional_entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn GetLastError() -> u32;
        fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
    }

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

    fn path_wide(path: &std::path::Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn key_path() -> Result<PathBuf, String> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| {
            "LOCALAPPDATA не задан: невозможно определить DPAPI-хранилище".to_string()
        })?;
        Ok(PathBuf::from(local)
            .join("MINTbrowser")
            .join("Secrets")
            .join("ai-api-key.dpapi"))
    }

    fn win_error(operation: &str) -> String {
        let code = unsafe { GetLastError() };
        format!("{} (Windows error {})", operation, code)
    }

    fn zero_allocated_blob(blob: &mut DataBlob) {
        if !blob.pb_data.is_null() {
            unsafe {
                for index in 0..blob.cb_data as usize {
                    std::ptr::write_volatile(blob.pb_data.add(index), 0);
                }
                LocalFree(blob.pb_data as *mut c_void);
            }
            blob.pb_data = null_mut();
            blob.cb_data = 0;
        }
    }

    fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let input = DataBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let description: Vec<u16> = "MINT Browser AI API key"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                description.as_ptr(),
                null(),
                null_mut(),
                null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(win_error("CryptProtectData не смог защитить API-ключ"));
        }
        if output.pb_data.is_null() || output.cb_data == 0 {
            zero_allocated_blob(&mut output);
            return Err("DPAPI вернул пустой зашифрованный ключ".to_string());
        }
        let encrypted =
            unsafe { slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec() };
        unsafe {
            LocalFree(output.pb_data as *mut c_void);
        }
        Ok(encrypted)
    }

    fn unprotect(encrypted: &[u8]) -> Result<Vec<u8>, String> {
        let input = DataBlob {
            cb_data: encrypted.len() as u32,
            pb_data: encrypted.as_ptr() as *mut u8,
        };
        let mut output = DataBlob {
            cb_data: 0,
            pb_data: null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null_mut(),
                null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(win_error(
                "CryptUnprotectData не смог расшифровать API-ключ для текущего пользователя",
            ));
        }
        if output.pb_data.is_null() || output.cb_data == 0 {
            zero_allocated_blob(&mut output);
            return Err("DPAPI вернул пустой расшифрованный ключ".to_string());
        }
        let plain =
            unsafe { slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec() };
        zero_allocated_blob(&mut output);
        Ok(plain)
    }

    pub fn store_key(key: &str) -> Result<(), String> {
        if key.is_empty() || key.len() > 16 * 1024 || key.chars().any(char::is_control) {
            return Err("Недопустимый API-ключ".to_string());
        }
        let encrypted = protect(key.as_bytes())?;
        let path = key_path()?;
        let parent = path
            .parent()
            .ok_or_else(|| "У DPAPI-файла отсутствует каталог".to_string())?;
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать DPAPI-каталог: {}", e))?;
        match fs::symlink_metadata(parent) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                return Err("Каталог DPAPI-хранилища не является обычным каталогом".to_string())
            }
            Err(error) => return Err(format!("Не удалось проверить DPAPI-каталог: {}", error)),
        }

        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err("DPAPI-файл существует, но не является обычным файлом".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Не удалось проверить DPAPI-файл: {}", error)),
        }

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temporary =
            path.with_file_name(format!("ai-api-key-{}-{}.tmp", std::process::id(), nonce));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| format!("Не удалось создать временный DPAPI-файл: {}", e))?;
        if let Err(error) = file.write_all(&encrypted).and_then(|_| file.sync_all()) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("Не удалось записать DPAPI-файл: {}", error));
        }
        drop(file);
        let source_wide = path_wide(&temporary);
        let destination_wide = path_wide(&path);
        let moved = unsafe {
            MoveFileExW(
                source_wide.as_ptr(),
                destination_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved == 0 {
            let error = win_error("Не удалось атомарно активировать DPAPI-файл");
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        Ok(())
    }

    pub fn load_key() -> Result<Option<String>, String> {
        let path = key_path()?;
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => metadata,
            Ok(_) => return Err("DPAPI-файл не является обычным файлом".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("Не удалось проверить DPAPI-файл: {}", error)),
        };
        if metadata.len() > 64 * 1024 {
            return Err("DPAPI-файл превышает допустимый размер".to_string());
        }
        let encrypted =
            fs::read(&path).map_err(|e| format!("Не удалось прочитать DPAPI-файл: {}", e))?;
        let plain = unprotect(&encrypted)?;
        match String::from_utf8(plain) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let mut bytes = error.into_bytes();
                for byte in &mut bytes {
                    unsafe {
                        std::ptr::write_volatile(byte as *mut u8, 0);
                    }
                }
                Err("DPAPI-хранилище содержит некорректный UTF-8".to_string())
            }
        }
    }

    pub fn clear_key() -> Result<(), String> {
        let path = key_path()?;
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                fs::remove_file(path).map_err(|e| format!("Не удалось удалить DPAPI-ключ: {}", e))
            }
            Ok(_) => Err("DPAPI-файл не является обычным файлом".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Не удалось проверить DPAPI-файл: {}", error)),
        }
    }
}

#[cfg(not(windows))]
mod secure_store {
    pub fn store_key(_key: &str) -> Result<(), String> {
        Err("Защищённое хранилище DPAPI доступно только в Windows".to_string())
    }
    pub fn load_key() -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn clear_key() -> Result<(), String> {
        Ok(())
    }
}

fn read_message() -> Result<Option<Value>, String> {
    let mut stdin = io::stdin().lock();
    let mut length = [0u8; 4];
    match stdin.read(&mut length[..1]) {
        Ok(0) => return Ok(None), // Clean EOF: the browser closed its Native Messaging port.
        Ok(1) => {}
        Ok(_) => unreachable!("reading one byte cannot return more than one byte"),
        Err(error) => {
            return Err(format!(
                "Не удалось прочитать заголовок Native Messaging: {}",
                error
            ))
        }
    }
    stdin
        .read_exact(&mut length[1..])
        .map_err(|e| format!("Неполный заголовок Native Messaging: {}", e))?;
    let size = u32::from_ne_bytes(length) as usize;
    if size == 0 || size > MAX_NATIVE_MESSAGE {
        return Err("Недопустимый размер сообщения Native Messaging".to_string());
    }
    let mut bytes = vec![0u8; size];
    if let Err(error) = stdin.read_exact(&mut bytes) {
        for byte in &mut bytes {
            unsafe {
                std::ptr::write_volatile(byte as *mut u8, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        return Err(format!(
            "Не удалось прочитать сообщение Native Messaging: {}",
            error
        ));
    }
    let parsed = serde_json::from_slice(&bytes);
    for byte in &mut bytes {
        unsafe {
            std::ptr::write_volatile(byte as *mut u8, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    parsed
        .map(Some)
        .map_err(|e| format!("Некорректный JSON запроса: {}", e))
}

fn take_string_field(request: &mut Value, field: &str) -> Option<String> {
    let value = request.as_object_mut()?.remove(field)?;
    match value {
        Value::String(value) => Some(value),
        _ => None,
    }
}

fn write_message(value: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("Ответ Native Messaging превышает 1 MiB".to_string());
    }
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(&(bytes.len() as u32).to_ne_bytes())
        .map_err(|e| e.to_string())?;
    stdout.write_all(&bytes).map_err(|e| e.to_string())?;
    stdout.flush().map_err(|e| e.to_string())
}

fn is_loopback(host: &str) -> bool {
    let host = host.trim_matches(|character| character == '[' || character == ']');
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        return match address {
            std::net::IpAddr::V4(value) => value == std::net::Ipv4Addr::LOCALHOST,
            std::net::IpAddr::V6(value) => value == std::net::Ipv6Addr::LOCALHOST,
        };
    }
    host.trim_end_matches('.').eq_ignore_ascii_case("localhost")
}

/// Parses the provider URL with the URL standard rather than splitting the
/// authority manually. The returned boolean identifies loopback endpoints so
/// a saved remote-provider key is never attached to a local inference request.
fn validate_api_base(raw: &str) -> Result<(String, bool), String> {
    let raw = raw.trim();
    if raw.len() > 2_048 || raw.chars().any(char::is_control) || raw.contains('\\') {
        return Err("Адрес API слишком длинный или содержит недопустимые символы".to_string());
    }
    let parsed = url::Url::parse(raw).map_err(|_| "Некорректный URL API".to_string())?;
    if parsed.username() != "" || parsed.password().is_some() {
        return Err("В адресе API не допускаются имя пользователя и пароль".to_string());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("В адресе API не допускаются query-параметры и fragment".to_string());
    }
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err("Поддерживаются только HTTPS и HTTP для loopback".to_string());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "В адресе API отсутствует hostname".to_string())?;
    let local = is_loopback(host);
    if scheme == "http" && !local {
        return Err(
            "Для удалённого API разрешён только HTTPS; HTTP допускается только для loopback"
                .to_string(),
        );
    }
    // Normalise URL syntax and remove the trailing root slash for API base joins.
    let normalized = parsed.as_str().trim_end_matches('/').to_string();
    Ok((normalized, local))
}

fn encode_path_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn response_text(body: &str, gemini: bool) -> Result<String, String> {
    let parsed: Value = serde_json::from_str(body)
        .map_err(|_| "API вернул ответ в неизвестном формате".to_string())?;
    let text = if gemini {
        parsed.pointer("/candidates/0/content/parts/0/text")
    } else {
        parsed.pointer("/choices/0/message/content")
    }
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .ok_or_else(|| "API вернул пустой ответ модели".to_string())?;
    Ok(text.to_string())
}

static HTTP_AGENT: OnceLock<ureq::Agent> = OnceLock::new();

fn http_agent() -> &'static ureq::Agent {
    HTTP_AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .redirects(0) // Do not forward API credentials through redirects.
            .timeout(Duration::from_secs(100))
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(90))
            .timeout_write(Duration::from_secs(30))
            .build()
    })
}

fn post_json(url: &str, api_key: &str, gemini: bool, payload: &Value) -> Result<String, String> {
    let body = payload.to_string();
    let agent = http_agent();
    let mut last_error = String::from("Не удалось выполнить запрос к API");
    for attempt in 0..3 {
        let mut request = agent.post(url).set("Content-Type", "application/json");
        if !api_key.is_empty() {
            if gemini {
                request = request.set("x-goog-api-key", api_key);
            } else {
                request = request.set("Authorization", &format!("Bearer {}", api_key));
            }
        }
        match request.send_string(&body) {
            Ok(response) => {
                let mut text = String::new();
                response
                    .into_reader()
                    .take(8 * 1024 * 1024 + 1)
                    .read_to_string(&mut text)
                    .map_err(|e| format!("Не удалось прочитать ответ API: {}", e))?;
                if text.len() > 8 * 1024 * 1024 {
                    return Err("Ответ API превышает допустимый размер 8 MiB".to_string());
                }
                return response_text(&text, gemini);
            }
            Err(ureq::Error::Status(status, _response)) => {
                // Do not echo arbitrary provider error bodies: some gateways reflect request data.
                last_error = format!("API вернул HTTP {}", status);
                if status != 429 && status != 503 {
                    break;
                }
            }
            Err(error) => {
                last_error = format!("Сетевая ошибка API: {}", error);
            }
        }
        if attempt < 2 {
            thread::sleep(Duration::from_millis(900 * (attempt as u64 + 1)));
        }
    }
    Err(last_error)
}

fn translate(request: &mut Value) -> Result<String, String> {
    let api_type = request
        .get("apiType")
        .and_then(Value::as_str)
        .unwrap_or("gemini")
        .to_ascii_lowercase();
    if api_type != "gemini" && api_type != "openai" {
        return Err(
            "Неподдерживаемый тип API: используйте Gemini или OpenAI-compatible".to_string(),
        );
    }
    let api_base = request
        .get("apiBase")
        .and_then(Value::as_str)
        .ok_or("Не указан apiBase")?
        .to_string();
    let provided_key = SecretString::new(take_string_field(request, "apiKey").unwrap_or_default());
    let api_model = request
        .get("apiModel")
        .and_then(Value::as_str)
        .ok_or("Не указана модель")?
        .to_string();
    let system = request
        .get("system")
        .and_then(Value::as_str)
        .ok_or("Не указана системная инструкция")?
        .to_string();
    let text = request
        .get("text")
        .and_then(Value::as_str)
        .ok_or("Не указан текст для перевода")?
        .to_string();
    if api_model.trim().is_empty()
        || api_model.len() > 256
        || api_model.chars().any(char::is_control)
    {
        return Err("Недопустимое имя модели API".to_string());
    }
    if system.len() > 128 * 1024 {
        return Err("Системная инструкция превышает 128 KiB".to_string());
    }
    if text.len() > 2 * 1024 * 1024 {
        return Err("Текст для одного запроса превышает 2 MiB".to_string());
    }
    if provided_key.as_str().len() > 16 * 1024
        || provided_key.as_str().chars().any(char::is_control)
    {
        return Err("Недопустимая длина или формат API-ключа".to_string());
    }

    let (base, local) = validate_api_base(&api_base)?;
    let api_key = if local {
        // Never send a saved remote-provider key to a local inference endpoint.
        SecretString::new(String::new())
    } else if !provided_key.as_str().trim().is_empty() {
        provided_key
    } else {
        SecretString::new(secure_store::load_key()?.unwrap_or_default())
    };
    if api_key.as_str().trim().is_empty() && !local {
        return Err(
            "Для удалённого API сохраните ключ в настройках расширения MINT AI Translate"
                .to_string(),
        );
    }

    let gemini = api_type == "gemini";
    let translated = if gemini {
        let url = format!(
            "{}/models/{}:generateContent",
            base,
            encode_path_component(&api_model)
        );
        let payload = json!({
            "systemInstruction": { "parts": [{"text": system}] },
            "contents": [{"role": "user", "parts": [{"text": text}]}],
            "generationConfig": {"temperature": 0.3}
        });
        post_json(&url, api_key.as_str(), true, &payload)?
    } else {
        let url = format!("{}/chat/completions", base);
        let payload = json!({
            "model": api_model,
            "temperature": 0.3,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": text}
            ]
        });
        post_json(&url, api_key.as_str(), false, &payload)?
    };
    // Chrome limits messages sent by a native host to 1 MiB. Keep a safe margin
    // for the JSON response envelope and request correlation ID.
    if translated.len() > MAX_NATIVE_TEXT_RESPONSE {
        return Err("Ответ перевода превышает безопасный лимит Native Messaging (768 KiB). Уменьшите размер фрагмента.".to_string());
    }
    Ok(translated)
}

fn memory_status_for(
    total_bytes: u64,
    available_bytes: u64,
    policy: &str,
    target: &str,
    base_idle_minutes: u64,
) -> Value {
    const MIB: u64 = 1024 * 1024;
    if policy == "off" || total_bytes == 0 {
        return json!({
            "ok": true,
            "policy": policy,
            "target": target,
            "pressure": "disabled",
            "totalMiB": total_bytes / MIB,
            "availableMiB": available_bytes / MIB,
            "recommendedIdleMinutes": 0,
            "maxDiscards": 0
        });
    }

    let total_mib = total_bytes / MIB;
    let available_mib = available_bytes / MIB;
    let available_ratio = available_bytes as f64 / total_bytes as f64;
    // "aggressive" начинает выгружать вкладки раньше (при большей доле ещё
    // свободной памяти), чем "low". Предназначено для явного выбора на
    // слабых машинах; поведение по умолчанию ("low"/"standard") не меняется.
    let (critical_mib, high_mib, moderate_mib, critical_ratio, high_ratio, moderate_ratio) =
        if target == "aggressive" {
            (1024, 1536, 2048, 0.16, 0.24, 0.30)
        } else if target == "low" {
            (768, 1152, 1536, 0.12, 0.18, 0.23)
        } else {
            (512, 896, 1280, 0.10, 0.15, 0.19)
        };

    let pressure = if available_mib <= critical_mib || available_ratio <= critical_ratio {
        "critical"
    } else if available_mib <= high_mib || available_ratio <= high_ratio {
        "high"
    } else if available_mib <= moderate_mib || available_ratio <= moderate_ratio {
        "moderate"
    } else {
        "normal"
    };

    let base_idle = base_idle_minutes.clamp(5, 180);
    let (recommended_idle, max_discards) = match (policy, pressure) {
        (_, "critical") if policy == "minimal" => (2, 5),
        (_, "high") if policy == "minimal" => (5, 3),
        (_, "moderate") if policy == "minimal" => (base_idle, 2),
        (_, "critical") => ((base_idle / 3).max(5), 3),
        (_, "high") => ((base_idle * 3 / 4).max(8), 2),
        (_, "moderate") => ((base_idle * 3 / 2).min(180), 1),
        _ => (0, 0),
    };

    json!({
        "ok": true,
        "policy": policy,
        "target": target,
        "pressure": pressure,
        "totalMiB": total_mib,
        "availableMiB": available_mib,
        "availablePercent": (available_ratio * 100.0 * 10.0).round() / 10.0,
        "recommendedIdleMinutes": recommended_idle,
        "maxDiscards": max_discards
    })
}

fn current_memory_status() -> Result<Value, String> {
    let policy = std::env::var("MINT_MEMORY_POLICY").unwrap_or_else(|_| "balanced".to_string());
    let target = std::env::var("MINT_MEMORY_TARGET").unwrap_or_else(|_| "low".to_string());
    let policy = match policy.as_str() {
        "off" | "balanced" | "minimal" => policy,
        _ => "off".to_string(),
    };
    let target = match target.as_str() {
        "low" | "standard" | "aggressive" => target,
        _ => "low".to_string(),
    };
    let idle = std::env::var("MINT_TAB_IDLE_MINUTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(20)
        .clamp(5, 180);
    let check_interval = std::env::var("MINT_MEMORY_CHECK_MINUTES")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(3)
        .clamp(1, 15);

    let mut system = System::new();
    system.refresh_memory();
    let total = system.total_memory();
    let available = system.available_memory();
    if total == 0 {
        return Err("Windows не вернула объём физической памяти".to_string());
    }
    let mut status = memory_status_for(total, available, &policy, &target, idle);
    if let Some(object) = status.as_object_mut() {
        object.insert("checkIntervalMinutes".to_string(), json!(check_interval));
    }
    Ok(status)
}

fn handle_request(request: &mut Value) -> Result<Value, String> {
    match request.get("action").and_then(Value::as_str) {
        Some("translate") => translate(request).map(|text| json!({"ok": true, "text": text})),
        Some("store_key") => {
            let secret =
                SecretString::new(take_string_field(request, "apiKey").unwrap_or_default());
            if secret.as_str().is_empty()
                || secret.as_str().len() > 16 * 1024
                || secret.as_str().chars().any(char::is_control)
            {
                return Err("Недопустимый API-ключ".to_string());
            }
            secure_store::store_key(secret.as_str())?;
            Ok(json!({"ok": true, "stored": true, "storage": "windows-dpapi"}))
        }
        Some("clear_key") => {
            secure_store::clear_key()?;
            Ok(json!({"ok": true, "cleared": true}))
        }
        Some("key_status") => {
            let key = SecretString::new(secure_store::load_key()?.unwrap_or_default());
            Ok(json!({"ok": true, "hasStoredKey": !key.as_str().is_empty()}))
        }
        Some("memory_status") => current_memory_status(),
        _ => Err("Неизвестная команда Native Messaging".to_string()),
    }
}

fn main() {
    let origin = std::env::args().nth(1).unwrap_or_default();
    if origin.trim_end_matches('/') != ALLOWED_ORIGIN.trim_end_matches('/') {
        let _ = write_message(&json!({"ok": false, "error": "Origin расширения не разрешён"}));
        std::process::exit(2);
    }

    // `connectNative()` keeps this host process alive for the lifetime of the
    // port. Reusing the process avoids starting a new Rust process for every
    // page-translation batch. `sendNativeMessage()` is also supported: EOF
    // after its single request ends this loop cleanly.
    loop {
        let mut request = match read_message() {
            Ok(Some(request)) => request,
            Ok(None) => break,
            Err(error) => {
                let _ = write_message(&json!({"ok": false, "error": error}));
                break;
            }
        };
        let request_id = request.get("requestId").and_then(Value::as_u64);
        let response = handle_request(&mut request)
            .unwrap_or_else(|error| json!({"ok": false, "error": error}));
        let mut response = response;
        if let (Some(id), Some(object)) = (request_id, response.as_object_mut()) {
            object.insert("requestId".to_string(), json!(id));
        }
        if write_message(&response).is_err() {
            // Oversized model output must not terminate a reusable host without
            // answering the caller. A pipe failure will also fail this fallback.
            let fallback = json!({
                "ok": false,
                "requestId": request_id,
                "error": "Ответ Native Messaging слишком велик или канал был закрыт"
            });
            if write_message(&fallback).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_pressure_policy_uses_low_ram_thresholds_and_off_behavior() {
        const MIB: u64 = 1024 * 1024;
        let critical = memory_status_for(4 * 1024 * MIB, 600 * MIB, "balanced", "low", 20);
        assert_eq!(critical["pressure"], "critical");
        assert_eq!(critical["maxDiscards"], 3);
        assert_eq!(critical["recommendedIdleMinutes"], 6);

        let high = memory_status_for(4 * 1024 * MIB, 1000 * MIB, "balanced", "low", 20);
        assert_eq!(high["pressure"], "high");
        assert_eq!(high["maxDiscards"], 2);

        let normal = memory_status_for(8 * 1024 * MIB, 4 * 1024 * MIB, "balanced", "low", 20);
        assert_eq!(normal["pressure"], "normal");
        assert_eq!(normal["maxDiscards"], 0);

        let disabled = memory_status_for(4 * 1024 * MIB, 400 * MIB, "off", "low", 20);
        assert_eq!(disabled["pressure"], "disabled");
        assert_eq!(disabled["maxDiscards"], 0);
    }

    #[test]
    fn memory_pressure_aggressive_target_triggers_earlier_than_low() {
        const MIB: u64 = 1024 * 1024;
        // 1900 МБ при 8 ГБ: доля ~23,2%, что выше порога "low" (23%, значит
        // normal), но ниже порога "aggressive" по значению (2048 МБ, значит
        // moderate). Показывает, что aggressive реагирует раньше low.
        let total = 8 * 1024 * MIB;
        let available = 1900 * MIB;

        let low = memory_status_for(total, available, "balanced", "low", 20);
        assert_eq!(low["pressure"], "normal");

        let aggressive = memory_status_for(total, available, "balanced", "aggressive", 20);
        assert_eq!(aggressive["pressure"], "moderate");
    }

    #[test]
    fn api_url_validation_only_allows_http_for_exact_loopback_hosts() {
        assert!(validate_api_base("http://api.example.com/v1").is_err());
        assert!(validate_api_base("http://localhost:11434/v1").is_ok());
        assert!(validate_api_base("http://localhost.:11434/v1").is_ok());
        assert!(validate_api_base("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_api_base("http://[::1]:11434/v1").is_ok());
        assert!(validate_api_base("http://localhost.evil/v1").is_err());
        assert!(validate_api_base("http://127.0.0.2/v1").is_err());
        assert!(validate_api_base("http://localhost:not-a-port/v1").is_err());
        assert!(validate_api_base("http://user@localhost/v1").is_err());
        assert!(validate_api_base("https://api.example.com/v1").is_ok());
        assert!(validate_api_base("https://api.example.com/v1?key=x").is_err());
        assert!(validate_api_base("https://api.example.com/v1#fragment").is_err());
        assert!(validate_api_base("file:///etc/passwd").is_err());
    }

    #[test]
    fn response_parser_extracts_gemini_and_openai_text() {
        let gemini = r#"{"candidates":[{"content":{"parts":[{"text":"Привет"}]}}]}"#;
        let openai = r#"{"choices":[{"message":{"content":"Hello"}}]}"#;
        assert_eq!(response_text(gemini, true).unwrap(), "Привет");
        assert_eq!(response_text(openai, false).unwrap(), "Hello");
        assert!(response_text("{}", true).is_err());
    }
}
