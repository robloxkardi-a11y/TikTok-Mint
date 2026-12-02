use std::net::{Ipv4Addr, UdpSocket};
use std::time::Duration;

/// Минимальный UDP DNS-клиент на чистом Rust (A-запись, без внешних крейтов)
pub fn resolve_a_via_dns(domain: &str, dns_server: &str) -> Option<Ipv4Addr> {
    let clean_domain = domain.trim().trim_end_matches('.');
    if clean_domain.is_empty() || clean_domain.len() > 253 || !clean_domain.is_ascii() {
        return None;
    }

    let target = if dns_server.contains(':') {
        dns_server.to_string()
    } else {
        format!("{}:53", dns_server.trim())
    };

    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect(&target).ok()?;
    let _ = socket.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = socket.set_write_timeout(Some(Duration::from_millis(1200)));

    let mut packet = Vec::with_capacity(64);
    // Header: ID=0x4D49 ("MI"), Flags=0x0100 (RD=1), QDCOUNT=1, AN=0, NS=0, AR=0
    packet.extend_from_slice(&[
        0x4D, 0x49, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ]);
    for label in clean_domain.split('.') {
        let bytes = label.as_bytes();
        if bytes.is_empty() || bytes.len() > 63 {
            return None;
        }
        packet.push(bytes.len() as u8);
        packet.extend_from_slice(bytes);
    }
    packet.push(0); // Конец имени
    packet.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]); // QTYPE=A (1), QCLASS=IN (1)

    socket.send(&packet).ok()?;

    let mut resp = [0u8; 512];
    let len = socket.recv(&mut resp).ok()?;
    if len < 12 || resp[0..2] != packet[0..2] || resp[2] & 0x80 == 0 || resp[3] & 0x0F != 0 {
        return None;
    }

    let qdcount = u16::from_be_bytes([resp[4], resp[5]]) as usize;
    let ancount = u16::from_be_bytes([resp[6], resp[7]]) as usize;
    if ancount == 0 {
        return None;
    }

    let mut pos = 12;
    // Пропускаем секцию вопросов
    for _ in 0..qdcount {
        pos = skip_dns_name(&resp[..len], pos)?;
        pos = pos.checked_add(4)?;
        if pos > len {
            return None;
        }
    }

    // Ищем первую A-запись (type=1, class=1, rdlength=4)
    for _ in 0..ancount {
        pos = skip_dns_name(&resp[..len], pos)?;
        if pos + 10 > len {
            return None;
        }
        let rtype = u16::from_be_bytes([resp[pos], resp[pos + 1]]);
        let rclass = u16::from_be_bytes([resp[pos + 2], resp[pos + 3]]);
        let rdlen = u16::from_be_bytes([resp[pos + 8], resp[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > len {
            return None;
        }
        if rtype == 1 && rclass == 1 && rdlen == 4 {
            return Some(Ipv4Addr::new(
                resp[pos],
                resp[pos + 1],
                resp[pos + 2],
                resp[pos + 3],
            ));
        }
        pos += rdlen;
    }

    None
}

fn skip_dns_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        if pos >= buf.len() {
            return None;
        }
        let b = buf[pos];
        if b == 0 {
            return Some(pos + 1);
        }
        if (b & 0xC0) == 0xC0 {
            // Сжатый указатель (2 байта)
            return if pos + 2 <= buf.len() {
                Some(pos + 2)
            } else {
                None
            };
        }
        pos = pos.checked_add(1 + (b as usize))?;
    }
}
