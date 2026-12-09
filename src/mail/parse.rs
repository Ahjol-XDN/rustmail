//! 邮件解析：用 `mail-parser` 从头/正文里提取主题、地址、正文与附件。
//!
//! 设计取舍：
//! - 列表页只取 `BODY[HEADER]`，避免 ENVELOPE 序列化差异，头部解析全部交给 `mail-parser`；
//! - 不渲染 HTML（无 webview），HTML-only 邮件使用 `mail-parser` 的文本转换结果。

use mail_parser::AddressList;

pub use crate::model::ParsedMessage;
use crate::model::{Address, AttachmentMeta};

/// 从邮件头解析出的元信息。
#[derive(Debug, Clone, Default)]
pub struct HeaderInfo {
    pub subject: String,
    pub from: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub date: Option<String>,
    pub message_id: Option<String>,
}

fn convert_mailboxes(list: Option<AddressList<'_>>) -> Vec<Address> {
    let Some(list) = list else {
        return Vec::new();
    };
    list.mailboxes()
        .filter_map(|mailbox| {
            let addr = mailbox.address()?.trim().to_string();
            if addr.is_empty() {
                return None;
            }
            Some(Address::new(mailbox.name().map(|n| n.to_string()), addr))
        })
        .collect()
}

/// 保证输入以空行结束，便于 `mail-parser` 把内容当成完整报文。
fn normalize(raw: &[u8]) -> Vec<u8> {
    let mut bytes = raw.to_vec();
    if !bytes.ends_with(b"\r\n\r\n") {
        while matches!(bytes.last(), Some(b'\r' | b'\n')) {
            bytes.pop();
        }
        bytes.extend_from_slice(b"\r\n\r\n");
    }
    bytes
}

/// 解析邮件头（可传入完整的 `BODY[HEADER]` 段）。
pub fn parse_headers(raw: &[u8]) -> HeaderInfo {
    let bytes = normalize(raw);
    let Some(message) = mail_parser::MessageParser::new().parse(&bytes) else {
        return HeaderInfo {
            subject: String::from_utf8_lossy(raw).to_string(),
            ..Default::default()
        };
    };
    HeaderInfo {
        subject: message.subject().unwrap_or_default().to_string(),
        from: convert_mailboxes(message.from()),
        to: convert_mailboxes(message.to()),
        cc: convert_mailboxes(message.cc()),
        date: message
            .date()
            .map(|d| d.to_rfc3339())
            .filter(|d| !d.is_empty()),
        message_id: message.message_id().map(|s| s.to_string()),
    }
}

/// 解析完整邮件：正文（text/html）与附件元信息。
pub fn parse_message(raw: &[u8]) -> ParsedMessage {
    let bytes = normalize(raw);
    let Some(message) = mail_parser::MessageParser::new().parse(&bytes) else {
        return ParsedMessage {
            text: String::from_utf8_lossy(raw).to_string(),
            ..Default::default()
        };
    };

    let mut text = message
        .text_bodies()
        .map(|body| body.to_string())
        .collect::<Vec<_>>()
        .join("\n\n");
    let html = message.html_bodies().next().map(|h| h.to_string());
    if text.trim().is_empty() {
        if let Some(html) = &html {
            text = html_to_text(html);
        }
    }

    let attachments = message
        .attachments()
        .enumerate()
        .map(|(index, part)| {
            let mime = part
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(sub) => format!("{}/{}", ct.ctype(), sub),
                    None => ct.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".to_string());
            AttachmentMeta {
                index,
                name: part
                    .attachment_name()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| format!("attachment-{}", index + 1)),
                mime,
                size: part.decoded_len(),
            }
        })
        .collect();

    ParsedMessage {
        subject: message.subject().unwrap_or_default().to_string(),
        from: convert_mailboxes(message.from()),
        to: convert_mailboxes(message.to()),
        cc: convert_mailboxes(message.cc()),
        date: message
            .date()
            .map(|d| d.to_rfc3339())
            .filter(|d| !d.is_empty()),
        message_id: message.message_id().map(|s| s.to_string()),
        text,
        html,
        attachments,
    }
}

/// 取出第 `index` 个附件的实际内容。
pub fn attachment_data(raw: &[u8], index: usize) -> Option<Vec<u8>> {
    let bytes = normalize(raw);
    let message = mail_parser::MessageParser::new().parse(&bytes)?;
    let data = message
        .attachments()
        .nth(index)
        .map(|part| part.decoded().into_owned());
    data
}

/// 极简 HTML 转文本：去掉标签、解码常见实体、保留段落换行。
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut in_script = false;
    let mut tag = String::new();
    let mut chars = html.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let lower = tag.to_ascii_lowercase();
                if lower.starts_with("script") || lower.starts_with("style") {
                    in_script = true;
                } else if lower.starts_with("/script") || lower.starts_with("/style") {
                    in_script = false;
                } else if (lower.starts_with("br")
                    || lower.starts_with("p")
                    || lower.starts_with("/p")
                    || lower.starts_with("/div")
                    || lower.starts_with("/tr")
                    || lower.starts_with("/li")
                    || lower.starts_with("hr"))
                    && !out.ends_with('\n')
                    && !out.is_empty()
                {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ if in_script => {}
            '&' => {
                let mut entity = String::new();
                while let Some(&next) = chars.peek() {
                    if next == ';' || entity.len() > 8 {
                        break;
                    }
                    entity.push(next);
                    chars.next();
                }
                if chars.peek() == Some(&';') {
                    chars.next();
                }
                out.push_str(&decode_entity(&entity));
            }
            '\r' => {}
            _ => out.push(ch),
        }
    }
    // 折叠多余空行
    let mut collapsed = String::with_capacity(out.len());
    let mut blank_run = 0;
    for line in out.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        collapsed.push_str(trimmed);
        collapsed.push('\n');
    }
    collapsed.trim().to_string()
}

fn decode_entity(entity: &str) -> String {
    match entity.to_ascii_lowercase().as_str() {
        "nbsp" => " ".to_string(),
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        "mdash" => "—".to_string(),
        "ndash" => "–".to_string(),
        "hellip" => "…".to_string(),
        other => {
            if let Some(hex) = other.strip_prefix("#x") {
                if let Ok(code) = u32::from_str_radix(hex, 16) {
                    if let Some(ch) = char::from_u32(code) {
                        return ch.to_string();
                    }
                }
            }
            if let Some(dec) = other.strip_prefix('#') {
                if let Ok(code) = dec.parse::<u32>() {
                    if let Some(ch) = char::from_u32(code) {
                        return ch.to_string();
                    }
                }
            }
            format!("&{entity};")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime::{build_message, BuildParams};
    use crate::model::{Address, OutgoingAttachment};

    fn sample_raw() -> Vec<u8> {
        let from = Address::new(Some("张三".into()), "zhangsan@example.com");
        let to = vec![Address::new(Some("李四".into()), "lisi@example.com")];
        let mut params = BuildParams::new(&from, &to, "周报：第 49 周", "本周完成了邮件客户端。");
        params.cc = &[];
        build_message(&params)
    }

    #[test]
    fn parses_headers_from_message() {
        let info = parse_headers(&sample_raw());
        assert_eq!(info.subject, "周报：第 49 周");
        assert_eq!(info.from.len(), 1);
        assert_eq!(info.from[0].addr, "zhangsan@example.com");
        assert_eq!(info.from[0].name.as_deref(), Some("张三"));
        assert_eq!(info.to[0].addr, "lisi@example.com");
        assert!(info.date.is_some());
        assert!(info.message_id.is_some());
    }

    #[test]
    fn parses_header_only_block() {
        let raw =
            b"From: a@b.com\r\nSubject: hello\r\nDate: Tue, 9 Dec 2026 10:00:00 +0800\r\n\r\n";
        let info = parse_headers(raw);
        assert_eq!(info.subject, "hello");
        assert_eq!(info.from[0].addr, "a@b.com");
    }

    #[test]
    fn parses_body_and_attachments() {
        let from = Address::address_only("me@example.com");
        let to = vec![Address::address_only("you@example.com")];
        let attachments = vec![OutgoingAttachment {
            file_name: "报告.txt".into(),
            data: "内容".as_bytes().to_vec(),
        }];
        let mut params = BuildParams::new(&from, &to, "附件测试", "正文内容");
        params.attachments = &attachments;
        let raw = build_message(&params);
        let parsed = parse_message(&raw);
        assert_eq!(parsed.subject, "附件测试");
        assert_eq!(parsed.text.trim(), "正文内容");
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].name, "报告.txt");
        assert_eq!(parsed.attachments[0].mime, "text/plain");
        let data = attachment_data(&raw, 0).unwrap();
        assert_eq!(data, "内容".as_bytes());
    }

    #[test]
    fn html_fallback_conversion() {
        let raw = "From: a@b.com\r\nSubject: html\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>你好&nbsp;世界</p><br><p>&amp; 结束</p></body></html>\r\n".as_bytes();
        let parsed = parse_message(raw);
        assert!(parsed.html.is_some());
        assert!(parsed.text.contains("你好"));
        assert!(parsed.text.contains("世界"));
        assert!(parsed.text.contains("结束"));
    }

    #[test]
    fn html_to_text_strips_tags_and_scripts() {
        let text = html_to_text("<div>标题</div><script>alert(1)</script><p>正文&#33;</p>");
        assert!(text.contains("标题"));
        assert!(text.contains("正文!"));
        assert!(!text.contains("alert"));
        assert!(!text.contains('<'));
    }
}
