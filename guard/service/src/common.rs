//! 各平台共用的小工具：经 TUN 的 DNS 探测、内核控制接口的 HTTP。

pub fn dns_query(id: u16, name: &str) -> Vec<u8> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        q.push(label.len() as u8);
        q.extend(label.bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// 有结果或者“没有这个名字”都算连通；SERVFAIL 说明内核没查到
pub fn dns_answered(reply: &[u8], id: u16) -> bool {
    reply.len() >= 12 && reply[..2] == id.to_be_bytes() && reply[2] & 0x80 != 0 && matches!(reply[3] & 0x0f, 0 | 3)
}

/// 用一个已经绑在 TUN 上的套接字查一个随机名字，免得拿到缓存。丢包重发一次。
pub fn probe(sock: &std::net::UdpSocket, random: &str) -> std::io::Result<bool> {
    use std::time::{Duration, Instant};
    sock.connect("1.1.1.1:53")?;
    let id = u16::from_str_radix(random.get(..4).unwrap_or("1"), 16).unwrap_or(1);
    let query = dns_query(id, &format!("{}.example.com", random.get(..16).unwrap_or("probe")));
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut buf = [0u8; 1500];
    for wait in [3, 5] {
        sock.send(&query)?;
        sock.set_read_timeout(Some(Duration::from_secs(wait)))?;
        loop {
            match sock.recv(&mut buf) {
                Ok(n) if dns_answered(&buf[..n], id) => return Ok(true),
                Ok(_) if Instant::now() < deadline => continue,
                _ => break,
            }
        }
    }
    Ok(false)
}

pub fn http_request(method: &str, path: &str, body: &str) -> String {
    format!("{method} {path} HTTP/1.1\r\nHost: core\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// 内核是 HTTP/1.1，可能分块
pub fn parse_http(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let mut body = &raw[split + 4..];
    if !head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Some((status, body.to_vec()));
    }
    let mut out = vec![];
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&body[..end]).ok()?.split(';').next()?.trim(), 16).ok()?;
        body = &body[end + 2..];
        if size == 0 {
            return Some((status, out));
        }
        out.extend(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_messages() {
        let q = dns_query(0x1234, "ab.example.com");
        assert_eq!(&q[..2], &[0x12, 0x34]);
        assert_eq!(&q[12..], b"\x02ab\x07example\x03com\x00\x00\x01\x00\x01");
        let reply = |flags: [u8; 2]| [&[0x12, 0x34, flags[0], flags[1]][..], &[0; 8]].concat();
        assert!(dns_answered(&reply([0x81, 0x80]), 0x1234));
        assert!(dns_answered(&reply([0x81, 0x83]), 0x1234), "没有这个名字也说明查通了");
        assert!(!dns_answered(&reply([0x81, 0x82]), 0x1234), "SERVFAIL");
        assert!(!dns_answered(&reply([0x01, 0x00]), 0x1234), "不是应答");
        assert!(!dns_answered(&reply([0x81, 0x80]), 0x9999) && !dns_answered(&[], 0x1234));
    }

    #[test]
    fn http_replies() {
        assert_eq!(parse_http(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"), Some((200, b"{}".to_vec())));
        assert_eq!(parse_http(b"HTTP/1.1 204 No Content\r\n\r\n"), Some((204, vec![])));
        assert_eq!(parse_http(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"), Some((200, b"abcde".to_vec())));
        for bad in [&b""[..], b"HTTP/1.1 200 OK\r\n", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc", b"nonsense\r\n\r\n"] {
            assert_eq!(parse_http(bad), None);
        }
    }
}
