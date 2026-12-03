use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

pub const ADBLOCK_LIST_URL: &str =
    "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=nohtml&showintro=0&mimetype=plaintext";

/// Встроенный базовый список доменов телеметрии Google
pub const TELEMETRY_DOMAINS: &[&str] = &[
    // Не блокируем Safe Browsing и инфраструктуру обновления компонентов:
    // эти сервисы поддерживают актуальность защитных баз Chromium.
    "optimizationguide-pa.googleapis.com",
    "chrome-variations.appspot.com",
];

/// Встроенный быстрый список ключевых рекламных и трекерных доменов (работает без расширений и без сети)
pub const CORE_AD_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "pagead2.googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "adservice.google.ru",
    "google-analytics.com",
    "www.google-analytics.com",
    "ssl.google-analytics.com",
    "googletagmanager.com",
    "www.googletagmanager.com",
    "googletagservices.com",
    "adsystem.com",
    "amazon-adsystem.com",
    "an.yandex.ru",
    "ads.adfox.ru",
    "adfox.yandex.ru",
    "mc.yandex.ru",
    "mc.yandex.com",
    "yabs.yandex.ru",
    "ads.vk.com",
    "top-fwz1.mail.ru",
    "counter.yadro.ru",
    "tns-counter.ru",
    "taboola.com",
    "cdn.taboola.com",
    "outbrain.com",
    "widgets.outbrain.com",
    "criteo.com",
    "static.criteo.net",
    "bidder.criteo.com",
    "adnxs.com",
    "ib.adnxs.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "casalemedia.com",
    "adsrvr.org",
    "scorecardresearch.com",
    "quantserve.com",
    "hotjar.com",
    "clarity.ms",
    "mc.webvisor.org",
    "connect.facebook.net",
    "pixel.facebook.com",
    "analytics.tiktok.com",
    "ads.tiktok.com",
    "ads-twitter.com",
    "analytics.twitter.com",
    "bat.bing.com",
    "adroll.com",
    "mgid.com",
    "jsc.mgid.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "exoclick.com",
    "trafficjunky.net",
    "juicyads.com",
    "sentry.io",
    "bugsnag.com",
    "mixpanel.com",
    "amplitude.com",
    "segment.io",
    "api.segment.io",
    "appsflyer.com",
    "adjust.com",
    "branch.io",
];

/// Перебирает домены из текста списка. Строка выделяет память только если в ней
/// есть заглавные буквы. `visit` возвращает false, чтобы остановить разбор досрочно.
pub fn for_each_list_domain<F: FnMut(&str) -> bool>(raw: &str, mut visit: F) {
    for line in raw.lines() {
        let mut s = line.trim();
        if s.is_empty() || s.starts_with('#') || s.starts_with('!') || s.starts_with('[') {
            continue;
        }
        // Поддержка hosts-формата "0.0.0.0 domain.com" или "127.0.0.1 domain.com"
        if let Some(rest) = s
            .strip_prefix("0.0.0.0")
            .or_else(|| s.strip_prefix("127.0.0.1"))
        {
            s = rest.trim();
        }
        if let Some((host, _)) = s.split_once('#') {
            s = host.trim();
        }
        let lowered: Cow<str> = if s.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(s.to_ascii_lowercase())
        } else {
            Cow::Borrowed(s)
        };
        let d: &str = &lowered;
        if d.contains('.')
            && !d.contains(' ')
            && !d.contains('/')
            && !d.contains('*')
            && d != "localhost"
            && !visit(d)
        {
            return;
        }
    }
}

pub fn parse_domain_list(raw: &str) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for_each_list_domain(raw, |d| {
        if !seen.contains(d) {
            seen.insert(d.to_string());
            out.push(d.to_string());
        }
        true
    });
    out
}

pub fn load_adblock_domains(list_path: &Path) -> HashSet<String> {
    let mut set: HashSet<String> = CORE_AD_DOMAINS.iter().map(|s| (*s).to_string()).collect();
    if let Ok(raw) = fs::read_to_string(list_path) {
        for d in parse_domain_list(&raw) {
            set.insert(d);
        }
    }
    set
}

pub fn download_adblock_list(dest: &Path) -> Result<usize, String> {
    const MAX_LIST_BYTES: u64 = 16 * 1024 * 1024;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(std::time::Duration::from_secs(30))
        .timeout_connect(std::time::Duration::from_secs(8))
        .timeout_read(std::time::Duration::from_secs(20))
        .build();
    let response = agent
        .get(ADBLOCK_LIST_URL)
        .call()
        .map_err(|e| format!("Ошибка загрузки базы блокировщика: {}", e))?;
    let expected_length = if let Some(length) = response.header("Content-Length") {
        let length = length.parse::<u64>().map_err(|_| {
            "Источник вернул некорректный Content-Length списка блокировки".to_string()
        })?;
        if length == 0 || length > MAX_LIST_BYTES {
            return Err("Размер списка блокировки выходит за лимит 16 MiB".to_string());
        }
        Some(length)
    } else {
        None
    };
    let mut body = Vec::new();
    response
        .into_reader()
        .take(MAX_LIST_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|e| format!("Ошибка чтения базы блокировщика: {}", e))?;
    if body.is_empty()
        || body.len() as u64 > MAX_LIST_BYTES
        || expected_length
            .map(|expected| expected != body.len() as u64)
            .unwrap_or(false)
    {
        return Err("Список блокировки пуст, неполон или превышает лимит 16 MiB".to_string());
    }
    let body = String::from_utf8(body)
        .map_err(|_| "Источник списка блокировки вернул невалидный UTF-8".to_string())?;
    let domains = parse_domain_list(&body);
    if domains.is_empty() {
        return Err("Получен пустой список доменов блокировщика.".to_string());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Не удалось создать каталог списка {}: {}",
                parent.display(),
                e
            )
        })?;
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("adblock.txt");
    let temporary = dest.with_file_name(format!(
        "{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        nonce
    ));
    let content = domains.join("\n");
    let write_result = (|| -> Result<(), String> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| format!("Не удалось создать временный список блокировки: {}", e))?;
        file.write_all(content.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| format!("Не удалось записать список блокировки: {}", e))?;
        drop(file);
        atomic_replace_file(&temporary, dest)
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(domains.len())
}

/// Строит строку --host-resolver-rules в безопасном лимите командной строки Windows (< 24 КБ)
/// Добавляет одно правило MAP, если оно помещается в лимит командной строки.
/// Возвращает false, когда места больше нет (дальше разбирать список незачем).
fn push_resolver_rule(rules: &mut String, seen: &mut HashSet<String>, domain: &str) -> bool {
    const MAX_LEN: usize = 24_000;
    if seen.contains(domain) {
        return true;
    }
    let needed = 13 + domain.len(); // "MAP " + domain + " 0.0.0.0,"
    if rules.len() + needed >= MAX_LEN {
        return false;
    }
    seen.insert(domain.to_string());
    if !rules.is_empty() {
        rules.push(',');
    }
    rules.push_str("MAP ");
    rules.push_str(domain);
    rules.push_str(" 0.0.0.0");
    true
}

/// Строит строку --host-resolver-rules в безопасном лимите командной строки Windows (< 24 КБ).
///
/// Раньше список из adblock.txt разбирался целиком (выделяя строку на каждый домен и
/// клонируя её в HashSet), хотя в строку правил помещается лишь небольшая его часть.
/// Теперь разбор идёт потоково и прекращается сразу, как только правила заполнили лимит.
/// Результат тот же: при переполнении прежний код тоже останавливался на первом домене,
/// который не влез.
pub fn build_host_resolver_rules(
    block_telemetry: bool,
    block_ads_dns: bool,
    list_path: &Path,
) -> Option<String> {
    if !block_telemetry && !block_ads_dns {
        return None;
    }

    const MAX_LEN: usize = 24_000;
    let mut rules = String::with_capacity(MAX_LEN);
    let mut seen: HashSet<String> = HashSet::new();

    if block_telemetry {
        for d in TELEMETRY_DOMAINS {
            push_resolver_rule(&mut rules, &mut seen, d);
        }
    }

    if block_ads_dns {
        let mut full = false;
        let mut wild = String::new();
        for d in CORE_AD_DOMAINS {
            if !push_resolver_rule(&mut rules, &mut seen, d) {
                full = true;
                break;
            }
            // Также блокируем *.domain для надёжности DNS-фильтрации
            wild.clear();
            wild.push_str("*.");
            wild.push_str(d);
            if !push_resolver_rule(&mut rules, &mut seen, &wild) {
                full = true;
                break;
            }
        }
        if !full {
            if let Ok(raw) = fs::read_to_string(list_path) {
                for_each_list_domain(&raw, |d| {
                    push_resolver_rule(&mut rules, &mut seen, d)
                });
            }
        }
    }

    if rules.is_empty() {
        None
    } else {
        Some(rules)
    }
}

fn host_from_authority(authority: &str) -> Option<String> {
    let authority = authority.trim();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }

    let host = if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        &rest[..end]
    } else {
        authority.split(':').next()?
    };
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

pub fn is_blocked_host(host: &str, blocked: &HashSet<String>) -> bool {
    let Some(clean) = host_from_authority(host) else {
        return false;
    };
    if blocked.contains(&clean) {
        return true;
    }
    let mut rest = clean.as_str();
    while let Some(pos) = rest.find('.') {
        rest = &rest[pos + 1..];
        if blocked.contains(rest) {
            return true;
        }
    }
    false
}

fn parse_http_target(target: &str, headers: &[String]) -> Option<(String, String)> {
    let (authority, path) = if let Some(rest) = target.strip_prefix("http://") {
        let boundary = rest
            .find(|ch| ch == '/' || ch == '?' || ch == '#')
            .unwrap_or(rest.len());
        let authority = &rest[..boundary];
        let suffix = &rest[boundary..];
        let suffix = suffix.split('#').next().unwrap_or("");
        let path = if suffix.is_empty() {
            "/".to_string()
        } else if suffix.starts_with('?') {
            format!("/{}", suffix)
        } else {
            suffix.to_string()
        };
        (authority.to_string(), path)
    } else if target.starts_with('/') || target.starts_with('?') {
        let host = headers.iter().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("host") {
                Some(value.trim().to_string())
            } else {
                None
            }
        })?;
        let path = if target.starts_with('?') {
            format!("/{}", target)
        } else {
            target.to_string()
        };
        (host, path)
    } else {
        return None;
    };

    host_from_authority(&authority)?;
    Some((authority, path))
}

fn read_bounded_line<R: BufRead>(reader: &mut R, max_len: usize) -> io::Result<Option<String>> {
    let mut line = String::new();
    let mut limited = (&mut *reader).take((max_len + 1) as u64);
    let read = limited.read_line(&mut line)?;
    drop(limited);
    if read == 0 {
        return Ok(None);
    }
    if read > max_len || !line.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "HTTP line exceeds configured limit",
        ));
    }
    Ok(Some(line))
}

fn copy_chunked_body<R: BufRead, W: Write>(reader: &mut R, writer: &mut W) -> io::Result<()> {
    loop {
        let size_line = read_bounded_line(reader, 128)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Оборвано chunked-тело запроса",
            )
        })?;
        writer.write_all(size_line.as_bytes())?;
        let size_token = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_token, 16).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidData, "Некорректный размер HTTP chunk")
        })?;

        if size == 0 {
            // После нулевого chunk передаём завершающие trailer-заголовки.
            let mut trailer_bytes = 0usize;
            loop {
                let trailer = read_bounded_line(reader, 16 * 1024)?.ok_or_else(|| {
                    io::Error::new(io::ErrorKind::UnexpectedEof, "Оборваны HTTP trailers")
                })?;
                trailer_bytes += trailer.len();
                if trailer_bytes > 32 * 1024 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "HTTP trailers exceed configured limit",
                    ));
                }
                writer.write_all(trailer.as_bytes())?;
                if trailer == "\r\n" || trailer == "\n" {
                    return Ok(());
                }
            }
        }

        let mut limited = (&mut *reader).take(size as u64);
        let copied = io::copy(&mut limited, writer)?;
        if copied != size as u64 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Оборван HTTP chunk",
            ));
        }
        drop(limited);
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
        if crlf != *b"\r\n" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Некорректный разделитель HTTP chunk",
            ));
        }
        writer.write_all(&crlf)?;
    }
}

const MAX_ACTIVE_TUNNELS: usize = 256;
static TUNNELS_ACTIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn handle_client(mut client: TcpStream, blocked: Arc<HashSet<String>>) {
    let Ok(cloned) = client.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let request_line = match read_bounded_line(&mut reader, 8192) {
        Ok(Some(line)) => line,
        _ => {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return;
        }
    };

    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else { return };
    let Some(target) = parts.next() else { return };
    let version = parts.next().unwrap_or("HTTP/1.1");
    if !version.starts_with("HTTP/1.") {
        let _ = client
            .write_all(b"HTTP/1.1 505 HTTP Version Not Supported\r\nConnection: close\r\n\r\n");
        return;
    }

    // Считываем заголовки с ограничением общего объёма, чтобы некорректный клиент
    // не мог заставить прокси бесконтрольно наращивать буфер.
    let mut headers = Vec::new();
    let mut expect_continue = false;
    let mut headers_bytes = 0usize;
    loop {
        let line = match read_bounded_line(&mut reader, 16 * 1024) {
            Ok(Some(line)) => line,
            _ => {
                let _ = client.write_all(
                    b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n",
                );
                return;
            }
        };
        headers_bytes += line.len();
        if headers_bytes > 64 * 1024 {
            let _ = client.write_all(
                b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n",
            );
            return;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, _)) = line.split_once(':') {
            let name = name.trim();
            // Прокси-заголовки и hop-by-hop Connection не пересылаются на origin.
            if name.eq_ignore_ascii_case("expect")
                && line.to_ascii_lowercase().contains("100-continue")
            {
                expect_continue = true;
            } else if !name.eq_ignore_ascii_case("proxy-connection")
                && !name.eq_ignore_ascii_case("proxy-authorization")
                && !name.eq_ignore_ascii_case("connection")
            {
                headers.push(line);
            }
        } else {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return;
        }
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        if is_blocked_host(target, &blocked) {
            let _ = client.write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
            return;
        }
        let Ok(mut upstream) = TcpStream::connect(target) else {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
            return;
        };
        if client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .is_err()
        {
            return;
        }

        let buffered = reader.buffer().to_vec();
        if !buffered.is_empty() && upstream.write_all(&buffered).is_err() {
            return;
        }

        // Туннель отдаём отдельным потокам и освобождаем рабочий поток пула сразу.
        // Раньше io::copy(upstream -> client) выполнялся прямо в рабочем потоке, и каждое
        // HTTPS-соединение занимало один из 2–8 потоков на всё время жизни, так что
        // параллельная загрузка страницы (десятки TLS-соединений) стояла в очереди.
        // Число одновременных туннелей ограничено, чтобы не плодить потоки без предела.
        if TUNNELS_ACTIVE.fetch_add(1, Ordering::AcqRel) >= MAX_ACTIVE_TUNNELS {
            TUNNELS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
            let _ = client.write_all(b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n");
            return;
        }
        if let (Ok(mut c_read), Ok(mut u_write), Ok(mut u_read), Ok(mut c_write)) = (
            client.try_clone(),
            upstream.try_clone(),
            upstream.try_clone(),
            client.try_clone(),
        ) {
            thread::spawn(move || {
                let _ = io::copy(&mut c_read, &mut u_write);
                let _ = u_write.shutdown(std::net::Shutdown::Write);
            });
            thread::spawn(move || {
                let _ = io::copy(&mut u_read, &mut c_write);
                let _ = c_write.shutdown(std::net::Shutdown::Write);
                TUNNELS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
            });
        } else {
            TUNNELS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        }
    } else {
        if target.starts_with("https://") {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return;
        }
        let Some((authority, path)) = parse_http_target(target, &headers) else {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return;
        };
        if is_blocked_host(&authority, &blocked) {
            let _ = client.write_all(
                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        }

        let transfer_encoding = headers.iter().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.trim().eq_ignore_ascii_case("transfer-encoding") {
                Some(value.trim().to_ascii_lowercase())
            } else {
                None
            }
        });
        let content_length_values: Vec<&str> = headers
            .iter()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.trim().eq_ignore_ascii_case("content-length") {
                    Some(value.trim())
                } else {
                    None
                }
            })
            .collect();
        let mut content_lengths = Vec::new();
        for value in content_length_values {
            let Ok(length) = value.parse::<u64>() else {
                let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
                return;
            };
            content_lengths.push(length);
        }
        if transfer_encoding.is_some() && !content_lengths.is_empty() {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return;
        }
        if transfer_encoding
            .as_deref()
            .is_some_and(|encoding| encoding != "chunked")
        {
            let _ = client.write_all(b"HTTP/1.1 501 Not Implemented\r\nConnection: close\r\n\r\n");
            return;
        }
        if content_lengths
            .first()
            .is_some_and(|first| content_lengths.iter().any(|length| length != first))
        {
            let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
            return;
        }

        let addr = if authority.starts_with('[') {
            // IPv6 authority: [address]:port
            if authority.contains("]:") {
                authority.clone()
            } else {
                format!("{}:80", authority)
            }
        } else if authority.rsplit_once(':').is_some() {
            authority.clone()
        } else {
            format!("{}:80", authority)
        };
        let Ok(mut upstream) = TcpStream::connect(&addr) else {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n");
            return;
        };

        let mut req = format!("{} {} {}\r\n", method, path, version);
        for h in headers {
            req.push_str(&h);
        }
        req.push_str("Connection: close\r\n\r\n");
        if upstream.write_all(req.as_bytes()).is_err() {
            return;
        }
        if expect_continue && client.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() {
            return;
        }

        if transfer_encoding.is_some() {
            if copy_chunked_body(&mut reader, &mut upstream).is_err() {
                let _ = client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
                return;
            }
        } else if let Some(body_len) = content_lengths.first().copied() {
            let mut limited = (&mut reader).take(body_len);
            match io::copy(&mut limited, &mut upstream) {
                Ok(copied) if copied == body_len => {}
                _ => {
                    let _ =
                        client.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
                    return;
                }
            }
        }

        let _ = upstream.shutdown(std::net::Shutdown::Write);
        let _ = io::copy(&mut upstream, &mut client);
    }
}

pub fn start_adblock_proxy(list_path: &Path) -> io::Result<(u16, thread::JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let blocked = Arc::new(load_adblock_domains(list_path));

    // Ограничиваем число одновременно обслуживаемых клиентов. Старый вариант
    // создавал новый системный поток на каждое входящее соединение без верхнего предела.
    let worker_count = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 8);
    let (sender, receiver) = mpsc::sync_channel::<TcpStream>(64);
    let receiver = Arc::new(Mutex::new(receiver));
    let mut started_workers = 0usize;

    for index in 0..worker_count {
        let rx = Arc::clone(&receiver);
        let domains = Arc::clone(&blocked);
        let spawn_result = thread::Builder::new()
            .name(format!("mint-proxy-worker-{}", index + 1))
            .spawn(move || loop {
                let next_stream = {
                    let guard = rx.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.recv()
                };
                let Ok(stream) = next_stream else { break };
                handle_client(stream, Arc::clone(&domains));
            });
        if spawn_result.is_ok() {
            started_workers += 1;
        }
    }

    if started_workers == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Other,
            "Не удалось запустить рабочие потоки HTTP-прокси",
        ));
    }

    let handle = thread::Builder::new()
        .name("mint-proxy-acceptor".into())
        .spawn(move || {
            for incoming in listener.incoming() {
                match incoming {
                    Ok(stream) => {
                        // Ограниченная очередь создаёт back-pressure вместо роста числа потоков.
                        if sender.send(stream).is_err() {
                            break;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })?;

    Ok((port, handle))
}

fn atomic_replace_file(temporary: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
        }
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        let source: Vec<u16> = temporary
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let target: Vec<u16> = destination
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let moved = unsafe {
            MoveFileExW(
                source.as_ptr(),
                target.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved == 0 {
            return Err(format!(
                "Не удалось атомарно заменить файл: {}",
                io::Error::last_os_error()
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(temporary, destination)
            .map_err(|error| format!("Не удалось атомарно активировать файл: {}", error))
    }
}

/// Atomically removes all previously generated dynamic rules. Used when a
/// user switches away from DNR mode, so stale extension rules cannot remain.
pub fn clear_dnr_rules(output_path: &Path) -> Result<(), String> {
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать каталог DNR: {}", e))?;
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file_name = output_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("adblock-rules.json");
    let temporary = output_path.with_file_name(format!(
        "{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        nonce
    ));
    if let Err(error) = fs::write(&temporary, b"[]\n") {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Не удалось записать пустой DNR ruleset: {}", error));
    }
    if let Err(error) = atomic_replace_file(&temporary, output_path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

/// Statistics returned by the Rust-to-DNR compilation step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DnrCompileStats {
    pub blocked_domains: usize,
    pub allow_exceptions: usize,
    pub skipped_lines: usize,
    pub generated_rules: usize,
}

/// Compiles hosts-format and simple ABP domain filters into Chrome MV3 DNR rules.
/// Complex cosmetic, regex, scriptlet and URL-pattern filters are intentionally skipped.
pub fn compile_dnr_rules(
    block_list_path: &Path,
    allow_list_path: &Path,
    output_path: &Path,
) -> Result<DnrCompileStats, String> {
    fn valid_domain(value: &str) -> bool {
        const COMMON_PUBLIC_SUFFIXES: &[&str] = &[
            "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "org.au", "co.nz", "org.nz",
            "ac.nz", "co.jp", "ne.jp", "or.jp", "com.cn", "net.cn", "org.cn", "com.br", "com.mx",
            "co.in", "firm.in", "net.in", "org.in", "co.kr", "or.kr", "com.sg", "com.tr", "co.za",
            "org.za",
        ];
        !value.is_empty()
            && value.len() <= 253
            && value.is_ascii()
            && value.contains('.')
            && !COMMON_PUBLIC_SUFFIXES.contains(&value)
            && value.parse::<std::net::IpAddr>().is_err()
            && value
                .split('.')
                .last()
                .map(|tld| tld.len() >= 2 && tld.bytes().any(|byte| byte.is_ascii_alphabetic()))
                .unwrap_or(false)
            && value.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    && !label.starts_with('-')
                    && !label.ends_with('-')
            })
    }

    fn abp_domain(line: &str) -> Option<String> {
        let mut value = line.trim();
        if value.starts_with("@@||") {
            value = &value[4..];
        } else if let Some(rest) = value.strip_prefix("||") {
            value = rest;
        } else {
            return None;
        }
        let end = value
            .find(|c: char| matches!(c, '^' | '$' | '*' | '/' | '|'))
            .unwrap_or(value.len());
        let suffix = &value[end..];
        // Only a pure domain-anchor rule is safely representable by requestDomains.
        // Rules with $options, paths or wildcards are skipped instead of broadened.
        if !suffix.is_empty() && suffix != "^" {
            return None;
        }
        let domain = value[..end].trim_end_matches('.').to_ascii_lowercase();
        valid_domain(&domain).then_some(domain)
    }

    fn load_rules(
        path: &Path,
        blocked: &mut HashSet<String>,
        allowed: &mut HashSet<String>,
        plain_domains_are_allow: bool,
        skipped_lines: &mut usize,
    ) {
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        for raw_line in raw.lines() {
            let raw = raw_line.trim();
            if raw.is_empty()
                || raw.starts_with('!')
                || raw.starts_with('#')
                || raw.starts_with('[')
            {
                continue;
            }
            // Parse ABP anchors before stripping hosts-style inline comments.
            // Otherwise a cosmetic rule like `example.com##.ad` could be
            // accidentally widened into a whole-domain network block.
            if raw.starts_with("@@||") {
                if let Some(domain) = abp_domain(raw) {
                    allowed.insert(domain);
                } else {
                    *skipped_lines += 1;
                }
                continue;
            }
            if raw.starts_with("||") {
                if let Some(domain) = abp_domain(raw) {
                    blocked.insert(domain);
                } else {
                    *skipped_lines += 1;
                }
                continue;
            }
            if ["##", "#@#", "#$#", "#?#"]
                .iter()
                .any(|marker| raw.contains(marker))
            {
                *skipped_lines += 1;
                continue;
            }
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }

            // Hosts format may list more than one alias on the same line.
            let mut fields = line.split_whitespace();
            let first = fields.next().unwrap_or("");
            if matches!(first, "0.0.0.0" | "127.0.0.1" | "::1") {
                let mut found = false;
                for field in fields {
                    found = true;
                    let host = field.trim_end_matches('.').to_ascii_lowercase();
                    if valid_domain(&host) && host != "localhost" {
                        if plain_domains_are_allow {
                            allowed.insert(host);
                        } else {
                            blocked.insert(host);
                        }
                    } else {
                        *skipped_lines += 1;
                    }
                }
                if !found {
                    *skipped_lines += 1;
                }
            } else {
                let host = first.trim_end_matches('.').to_ascii_lowercase();
                if valid_domain(&host) && host != "localhost" {
                    if plain_domains_are_allow {
                        allowed.insert(host);
                    } else {
                        blocked.insert(host);
                    }
                } else {
                    *skipped_lines += 1;
                }
            }
        }
    }

    fn has_parent(domain: &str, domains: &HashSet<String>) -> bool {
        let mut suffix = domain;
        while let Some((_, parent)) = suffix.split_once('.') {
            if domains.contains(parent) {
                return true;
            }
            suffix = parent;
        }
        false
    }

    let mut blocked: HashSet<String> = CORE_AD_DOMAINS.iter().map(|d| d.to_string()).collect();
    let mut allowed = HashSet::new();
    let mut skipped_lines = 0usize;
    load_rules(
        block_list_path,
        &mut blocked,
        &mut allowed,
        false,
        &mut skipped_lines,
    );
    let mut ignored_block_domains = HashSet::new();
    load_rules(
        allow_list_path,
        &mut ignored_block_domains,
        &mut allowed,
        true,
        &mut skipped_lines,
    );

    // A requestDomains entry already matches all subdomains. Remove redundant
    // children before grouping, and let an allow exception suppress covered
    // block rules while retaining more-specific allow rules under a blocked parent.
    let all_allowed = allowed.clone();
    allowed.retain(|domain| !has_parent(domain, &all_allowed));
    let compact_allowed = allowed.clone();
    let all_blocked = blocked.clone();
    blocked.retain(|domain| {
        !has_parent(domain, &all_blocked)
            && !compact_allowed.contains(domain)
            && !has_parent(domain, &compact_allowed)
    });

    let mut blocked: Vec<String> = blocked.into_iter().collect();
    let mut allowed: Vec<String> = allowed.into_iter().collect();
    blocked.sort_unstable();
    allowed.sort_unstable();

    // Keep headroom for older Chromium versions while using grouped domain
    // conditions to avoid one DNR rule per hostname.
    const DOMAINS_PER_RULE: usize = 100;
    const MAX_RULES: usize = 4_000;
    let block_groups = blocked.chunks(DOMAINS_PER_RULE).count();
    let allow_groups = allowed.chunks(DOMAINS_PER_RULE).count();
    let generated_rules = block_groups + allow_groups;
    if generated_rules > MAX_RULES {
        return Err(format!(
            "Слишком много доменных правил для DNR: {} правил, лимит MINT {}",
            generated_rules, MAX_RULES
        ));
    }

    const RESOURCE_TYPES: &str = "[\"main_frame\",\"sub_frame\",\"stylesheet\",\"script\",\"image\",\"font\",\"object\",\"xmlhttprequest\",\"ping\",\"media\",\"websocket\",\"other\"]";
    let mut json = String::from("[\n");
    let mut first = true;
    let mut push_groups = |domains: &[String], start_id: u32, priority: u32, action: &str| {
        for (index, group) in domains.chunks(DOMAINS_PER_RULE).enumerate() {
            if !first {
                json.push_str(",\n");
            }
            first = false;
            json.push_str(&format!(
                "{{\"id\":{},\"priority\":{},\"action\":{{\"type\":\"{}\"}},\"condition\":{{\"requestDomains\":[",
                start_id + index as u32, priority, action
            ));
            for (domain_index, domain) in group.iter().enumerate() {
                if domain_index > 0 {
                    json.push(',');
                }
                // `valid_domain` permits only a JSON-safe ASCII hostname alphabet.
                json.push('"');
                json.push_str(domain);
                json.push('"');
            }
            json.push_str("],\"resourceTypes\":");
            json.push_str(RESOURCE_TYPES);
            json.push_str("}}");
        }
    };
    push_groups(&blocked, 1, 1, "block");
    // Higher priority makes explicit allow exceptions win over block rules.
    push_groups(&allowed, 20_001, 2, "allow");
    json.push_str("\n]\n");

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать каталог DNR: {}", e))?;
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file_name = output_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("adblock-rules.json");
    let temporary = output_path.with_file_name(format!(
        "{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        nonce
    ));
    fs::write(&temporary, json.as_bytes())
        .map_err(|e| format!("Не удалось записать временные DNR rules: {}", e))?;
    if let Err(error) = atomic_replace_file(&temporary, output_path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(DnrCompileStats {
        blocked_domains: blocked.len(),
        allow_exceptions: allowed.len(),
        skipped_lines,
        generated_rules,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_dnr_replaces_existing_rules_with_empty_json() {
        let root = std::env::temp_dir().join(format!("mint-dnr-clear-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let output = root.join("adblock-rules.json");
        fs::write(&output, b"[{\"id\":1}]").unwrap();
        clear_dnr_rules(&output).unwrap();
        let rules: serde_json::Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(rules, serde_json::json!([]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_copy_chunked_body_preserves_multichunk_payload_and_trailers() {
        let input = b"4\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Checksum: ok\r\n\r\n";
        let mut reader = BufReader::new(&input[..]);
        let mut output = Vec::new();
        copy_chunked_body(&mut reader, &mut output).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn test_parse_http_target_absolute_and_origin_form() {
        let absolute = parse_http_target("http://example.com:8080/path?q=1", &[]).unwrap();
        assert_eq!(absolute.0, "example.com:8080");
        assert_eq!(absolute.1, "/path?q=1");

        let origin =
            parse_http_target("/search?q=1", &["Host: example.com\r\n".to_string()]).unwrap();
        assert_eq!(origin.0, "example.com");
        assert_eq!(origin.1, "/search?q=1");
    }

    #[test]
    fn test_is_blocked_host() {
        let mut set = HashSet::new();
        set.insert("doubleclick.net".to_string());
        set.insert("mc.yandex.ru".to_string());

        assert!(is_blocked_host("ad.doubleclick.net:443", &set));
        assert!(is_blocked_host("doubleclick.net", &set));
        assert!(is_blocked_host("mc.yandex.ru:443", &set));
        assert!(!is_blocked_host("yandex.ru:443", &set));
        assert!(!is_blocked_host("google.com:443", &set));
    }

    #[test]
    fn test_dnr_compiler_creates_block_and_allow_rules() {
        let root = std::env::temp_dir().join(format!("mint-dnr-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let block = root.join("adblock.txt");
        let allow = root.join("allow.txt");
        let output = root.join("adblock-rules.json");
        fs::write(&block, "0.0.0.0 ads.example.com\n127.0.0.1 cdn.example.net # comment\n||tracker.example.org^\n||not-broadened.example^$script\nexample.com##.ad\nfoo.example.net#@#.widget\n").unwrap();
        fs::write(&allow, "safe.example.com\n@@||trusted.example.net^\n").unwrap();
        let stats = compile_dnr_rules(&block, &allow, &output).unwrap();
        assert!(stats.blocked_domains >= 2);
        assert_eq!(stats.allow_exceptions, 2);
        assert_eq!(stats.skipped_lines, 3);
        assert!(stats.generated_rules >= 2);
        let value: serde_json::Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        assert!(value.as_array().unwrap().len() >= 2);
        let rendered = value.to_string();
        assert!(rendered.contains("ads.example.com"));
        assert!(rendered.contains("cdn.example.net"));
        assert!(rendered.contains("tracker.example.org"));
        assert!(rendered.contains("safe.example.com"));
        assert!(!rendered.contains("not-broadened.example"));
        assert!(!rendered.contains("\"example.com\""));
        assert!(!rendered.contains("\"foo.example.net\""));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_parse_domain_list() {
        let raw = "
            # comment
            0.0.0.0 ads.example.com
            127.0.0.1 tracker.example.org # inline
            localhost
            banner.test.net
        ";
        let list = parse_domain_list(raw);
        assert_eq!(
            list,
            vec!["ads.example.com", "tracker.example.org", "banner.test.net"]
        );
    }
    #[test]
    fn test_dnr_compiler_compacts_child_domains_and_respects_parent_allow() {
        let root =
            std::env::temp_dir().join(format!("mint-dnr-compact-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let block = root.join("block.txt");
        let allow = root.join("allow.txt");
        let output = root.join("rules.json");
        fs::write(&block, "0.0.0.0 example.com\n0.0.0.0 ads.example.com\n0.0.0.0 tracker.test.net\n0.0.0.0 co.uk\n").unwrap();
        fs::write(&allow, "@@||safe.tracker.test.net^\n").unwrap();
        let stats = compile_dnr_rules(&block, &allow, &output).unwrap();
        assert!(stats.skipped_lines >= 1);
        let rules: serde_json::Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
        let domains: Vec<String> = rules
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|rule| {
                rule.pointer("/condition/requestDomains")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
            })
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        assert!(domains.contains(&"example.com".to_string()));
        assert!(!domains.contains(&"ads.example.com".to_string()));
        assert!(domains.contains(&"safe.tracker.test.net".to_string()));
        assert!(!domains.contains(&"co.uk".to_string()));
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod streaming_tests {
    use super::*;

    #[test]
    fn test_for_each_list_domain_stops_early_and_lowercases() {
        let raw = "0.0.0.0 A.Example.com\nb.example.com\nc.example.com\n";
        let mut seen = Vec::new();
        for_each_list_domain(raw, |d| {
            seen.push(d.to_string());
            seen.len() < 2
        });
        assert_eq!(seen, vec!["a.example.com", "b.example.com"]);
    }
}
