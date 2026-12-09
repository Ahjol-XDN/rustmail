//! MIME 邮件构建：RFC 5322 头部、RFC 2047 编码字、base64 正文、附件与 RFC 2231 文件名。

use base64::Engine as _;
use chrono::{DateTime, FixedOffset, Local};

use crate::model::{Address, OutgoingAttachment};

/// 构建邮件所需的输入。
pub struct BuildParams<'a> {
    pub from: &'a Address,
    pub to: &'a [Address],
    pub cc: &'a [Address],
    pub subject: &'a str,
    pub body: &'a str,
    pub attachments: &'a [OutgoingAttachment],
    /// 自定义 Date（演示数据用它制造时间差），None 表示当前时间。
    pub date: Option<DateTime<FixedOffset>>,
}

impl<'a> BuildParams<'a> {
    pub fn new(from: &'a Address, to: &'a [Address], subject: &'a str, body: &'a str) -> Self {
        Self {
            from,
            to,
            cc: &[],
            subject,
            body,
            attachments: &[],
            date: None,
        }
    }
}

/// 把地址格式化成头部值（显示名按需 RFC 2047 编码）。
pub fn format_address(addr: &Address) -> String {
    match &addr.name {
        Some(name) if !name.is_empty() => {
            let encoded = encode_header_value(name);
            if encoded.starts_with("=?") {
                format!("{encoded} <{}>", addr.addr)
            } else if name.contains(['<', '>', ',', ';', '"', '\\']) || name.contains(':') {
                format!("\"{}\" <{}>", name.replace('"', "'"), addr.addr)
            } else {
                format!("{name} <{}>", addr.addr)
            }
        }
        _ => addr.addr.clone(),
    }
}

/// 宽松解析地址列表：支持逗号/分号分隔、`显示名 <a@b>`、纯地址。
pub fn parse_address_list(input: &str) -> Vec<Address> {
    let mut result = Vec::new();
    for raw in split_addresses(input) {
        let item = raw.trim();
        if item.is_empty() {
            continue;
        }
        if let (Some(start), Some(end)) = (item.rfind('<'), item.rfind('>')) {
            if end > start {
                let addr = item[start + 1..end].trim().to_string();
                if addr.is_empty() {
                    continue;
                }
                let name = item[..start].trim().trim_matches('"').trim().to_string();
                result.push(Address::new(
                    if name.is_empty() { None } else { Some(name) },
                    addr,
                ));
                continue;
            }
        }
        // 形如 `a@b.com (注释)` 或裸地址
        let addr = item.split(['(', ' ', '\t']).next().unwrap_or(item).trim();
        if !addr.is_empty() {
            result.push(Address::address_only(addr));
        }
    }
    result
}

/// 按逗号/分号切分，但忽略引号内与尖括号内的分隔符。
fn split_addresses(input: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut in_angle = false;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => {
                escaped = true;
                current.push(ch);
            }
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            '<' if !in_quotes => {
                in_angle = true;
                current.push(ch);
            }
            '>' if !in_quotes => {
                in_angle = false;
                current.push(ch);
            }
            ',' | ';' if !in_quotes && !in_angle => {
                items.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        items.push(current);
    }
    items
}

/// 非 ASCII 头部值编码为 RFC 2047 B-encoded words；ASCII 原样返回。
pub fn encode_header_value(text: &str) -> String {
    let text = text.replace(['\r', '\n'], " ");
    if text.is_ascii() {
        return text;
    }
    // 每个 encoded-word 最长 75 字节：`=?UTF-8?B?` (10) + base64 + `?=` (2) <= 75
    // 取 45 字节原始数据（45 % 3 == 0），编码后 60 字符，整词 72 字节。
    const CHUNK: usize = 45;
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let mut end = (start + CHUNK).min(bytes.len());
        // 不要切断 UTF-8 字符
        while end < bytes.len() && (bytes[end] & 0b1100_0000) == 0b1000_0000 {
            end -= 1;
        }
        if end == start {
            end = bytes.len();
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes[start..end]);
        out.push(format!("=?UTF-8?B?{encoded}?="));
        start = end;
    }
    out.join("\r\n ")
}

/// 直接对任意 UTF-8 文本做 base64（不折行）。
pub fn base64_encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// base64 并按 76 列折行（用于正文与附件）。
pub fn base64_wrapped(data: &[u8]) -> String {
    let encoded = base64_encode(data);
    let mut out = String::with_capacity(encoded.len() + encoded.len() / 76 + 4);
    let bytes = encoded.as_bytes();
    for chunk in bytes.chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push_str("\r\n");
    }
    out
}

/// 按扩展名猜 MIME 类型。
pub fn guess_mime(file_name: &str) -> &'static str {
    let ext = std::path::Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "log" | "md" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
}

/// 附件名的 ASCII 回退版本，供旧客户端显示。
fn ascii_fallback_name(name: &str) -> String {
    let base = std::path::Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment");
    let sanitized: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.trim_matches('_').is_empty() {
        "attachment".to_string()
    } else {
        sanitized
    }
}

/// RFC 2231 百分号编码（UTF-8）。
fn rfc2231_encode(name: &str) -> String {
    let mut out = String::new();
    for byte in name.as_bytes() {
        let b = *byte;
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 生成完整 RFC 5322 报文（CRLF 行尾）。
pub fn build_message(params: &BuildParams<'_>) -> Vec<u8> {
    let date = params.date.unwrap_or_else(|| Local::now().fixed_offset());
    let domain = params
        .from
        .addr
        .rsplit('@')
        .next()
        .filter(|d| !d.is_empty())
        .unwrap_or("rustmail.local");
    let message_id = format!("<{}@{}>", uuid::Uuid::new_v4(), domain);

    let mut head = String::new();
    head.push_str(&format!("Date: {}\r\n", date.to_rfc2822()));
    head.push_str(&format!("From: {}\r\n", format_address(params.from)));
    if !params.to.is_empty() {
        head.push_str(&format!(
            "To: {}\r\n",
            params
                .to
                .iter()
                .map(format_address)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !params.cc.is_empty() {
        head.push_str(&format!(
            "Cc: {}\r\n",
            params
                .cc
                .iter()
                .map(format_address)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    head.push_str(&format!(
        "Subject: {}\r\n",
        encode_header_value(params.subject)
    ));
    head.push_str(&format!("Message-ID: {message_id}\r\n"));
    head.push_str("MIME-Version: 1.0\r\n");
    head.push_str("X-Mailer: RustMail\r\n");

    let body_b64 = base64_wrapped(params.body.as_bytes());
    let mut out = Vec::with_capacity(head.len() + body_b64.len() + 1024);

    if params.attachments.is_empty() {
        head.push_str("Content-Type: text/plain; charset=\"utf-8\"\r\n");
        head.push_str("Content-Transfer-Encoding: base64\r\n");
        head.push_str("\r\n");
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(body_b64.as_bytes());
    } else {
        let boundary = format!("----RustMail_{}", uuid::Uuid::new_v4().simple());
        head.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n"
        ));
        head.push_str("\r\n");
        out.extend_from_slice(head.as_bytes());

        let part_head = format!(
            "--{boundary}\r\nContent-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: base64\r\n\r\n"
        );
        out.extend_from_slice(part_head.as_bytes());
        out.extend_from_slice(body_b64.as_bytes());

        for attachment in params.attachments {
            let mime = guess_mime(&attachment.file_name);
            let safe = ascii_fallback_name(&attachment.file_name);
            let encoded_name = rfc2231_encode(&attachment.file_name);
            let part = format!(
                "--{boundary}\r\n\
                 Content-Type: {mime}; name=\"{safe}\"\r\n\
                 Content-Transfer-Encoding: base64\r\n\
                 Content-Disposition: attachment; filename*=UTF-8''{encoded_name}; filename=\"{safe}\"\r\n\r\n"
            );
            out.extend_from_slice(part.as_bytes());
            out.extend_from_slice(base64_wrapped(&attachment.data).as_bytes());
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    }

    out
}

/// 把 `n` 字节数据格式化成人类可读大小。
pub fn human_size(bytes: usize) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OutgoingAttachment;

    #[test]
    fn parses_address_lists() {
        let list = parse_address_list("张三 <a@b.com>, c@d.com; \"李, 四\" <e@f.com>");
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].name.as_deref(), Some("张三"));
        assert_eq!(list[0].addr, "a@b.com");
        assert_eq!(list[1].addr, "c@d.com");
        assert_eq!(list[2].name.as_deref(), Some("李, 四"));
        assert_eq!(list[2].addr, "e@f.com");
        assert!(parse_address_list(" , ; ").is_empty());
    }

    #[test]
    fn encodes_non_ascii_header_values() {
        assert_eq!(encode_header_value("Hello"), "Hello");
        let encoded = encode_header_value("你好，世界");
        assert!(encoded.starts_with("=?UTF-8?B?"));
        assert!(encoded.contains("?="));
        for word in encoded.split("\r\n ") {
            assert!(word.len() <= 75, "encoded word too long: {}", word.len());
        }
    }

    #[test]
    fn builds_simple_message() {
        let from = Address::new(Some("张三".into()), "zhangsan@example.com");
        let to = vec![Address::new(Some("李四".into()), "lisi@example.com")];
        let params = BuildParams::new(&from, &to, "测试主题 hello", "正文第一行\r\n第二行");
        let raw = build_message(&params);
        let text = String::from_utf8(raw).unwrap();
        assert!(text.contains("From: =?UTF-8?B?"));
        assert!(text.contains("Subject: =?UTF-8?B?"));
        assert!(text.contains("Content-Type: text/plain; charset=\"utf-8\""));
        assert!(text.contains("MIME-Version: 1.0"));
        assert!(text.contains("Message-ID: <"));

        let parsed = mail_parser::MessageParser::new()
            .parse(text.as_bytes())
            .unwrap();
        assert_eq!(parsed.subject().unwrap(), "测试主题 hello");
        assert_eq!(parsed.body_text(0).unwrap(), "正文第一行\r\n第二行");
    }

    #[test]
    fn builds_multipart_with_attachment() {
        let from = Address::address_only("me@example.com");
        let to = vec![Address::address_only("you@example.com")];
        let attachments = vec![OutgoingAttachment {
            file_name: "会议纪要.txt".into(),
            data: "第一行\n第二行\n".as_bytes().to_vec(),
        }];
        let mut params = BuildParams::new(&from, &to, "带附件", "见附件");
        params.attachments = &attachments;
        let raw = build_message(&params);
        let text = String::from_utf8(raw).unwrap();
        assert!(text.contains("multipart/mixed; boundary="));
        assert!(text.contains("filename*=UTF-8''"));
        assert!(text.contains("text/plain"));

        let parsed = mail_parser::MessageParser::new()
            .parse(text.as_bytes())
            .unwrap();
        let attachment = parsed.attachments().next().expect("attachment");
        assert_eq!(attachment.attachment_name(), Some("会议纪要.txt"));
        assert_eq!(attachment.decoded(), "第一行\n第二行\n".as_bytes());
    }

    #[test]
    fn mime_type_guessing_and_sizes() {
        assert_eq!(guess_mime("a.PNG"), "image/png");
        assert_eq!(guess_mime("noext"), "application/octet-stream");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
    }

    #[test]
    fn wraps_base64_at_76_columns() {
        let data = vec![b'x'; 300];
        let wrapped = base64_wrapped(&data);
        for line in wrapped.trim_end().split("\r\n") {
            assert!(line.len() <= 76);
        }
    }
}
