//! 领域数据模型：邮件地址、文件夹、邮件头、正文与附件、写信草稿。

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

/// 一个邮件地址（可带显示名）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub name: Option<String>,
    pub addr: String,
}

impl Address {
    pub fn new(name: Option<String>, addr: impl Into<String>) -> Self {
        let name = name.and_then(|n| {
            let n = n.trim().trim_matches('"').trim().to_string();
            if n.is_empty() {
                None
            } else {
                Some(n)
            }
        });
        Self {
            name,
            addr: addr.into(),
        }
    }

    /// 仅地址部分，用于协议层。
    pub fn address_only(addr: impl Into<String>) -> Self {
        Self {
            name: None,
            addr: addr.into(),
        }
    }

    /// 形如 `张三 <a@b.com>` 的展示文本。
    pub fn display(&self) -> String {
        match &self.name {
            Some(name) if !name.is_empty() => format!("{name} <{}>", self.addr),
            _ => self.addr.clone(),
        }
    }
}

impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display())
    }
}

/// imap 文件夹（邮箱）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub delimiter: Option<char>,
    pub attributes: Vec<String>,
    pub unread: Option<u32>,
    pub total: Option<u32>,
}

impl Folder {
    pub fn is_selectable(&self) -> bool {
        !self
            .attributes
            .iter()
            .any(|a| a.eq_ignore_ascii_case("\\Noselect"))
    }

    /// 展示名：INBOX 显示为「收件箱」，常见英文名做本地化。
    pub fn display_name(&self) -> String {
        let leaf = self
            .delimiter
            .and_then(|d| self.name.rsplit(d).next())
            .unwrap_or(&self.name);
        match leaf.to_ascii_uppercase().as_str() {
            "INBOX" => "收件箱".to_string(),
            "SENT" | "SENT ITEMS" | "SENT MESSAGES" => "已发送".to_string(),
            "DRAFTS" => "草稿".to_string(),
            "TRASH" | "DELETED ITEMS" | "DELETED MESSAGES" => "已删除".to_string(),
            "JUNK" | "SPAM" => "垃圾邮件".to_string(),
            "ARCHIVE" => "归档".to_string(),
            _ => leaf.to_string(),
        }
    }
}

/// 列表页用的邮件头信息。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessageHeader {
    pub uid: u32,
    pub seq: u32,
    pub subject: String,
    pub from: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// RFC3339 字符串，便于 JSON 序列化。
    pub date: Option<String>,
    pub size: Option<u32>,
    pub flags: Vec<String>,
    pub message_id: Option<String>,
}

impl MessageHeader {
    pub fn is_seen(&self) -> bool {
        self.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen"))
    }

    pub fn is_flagged(&self) -> bool {
        self.flags
            .iter()
            .any(|f| f.eq_ignore_ascii_case("\\Flagged"))
    }

    pub fn subject_or_placeholder(&self) -> &str {
        if self.subject.trim().is_empty() {
            "（无主题）"
        } else {
            &self.subject
        }
    }

    pub fn from_display(&self) -> String {
        match self.from.first() {
            Some(a) => match &a.name {
                Some(name) if !name.is_empty() => name.clone(),
                _ => a.addr.clone(),
            },
            None => "（未知发件人）".to_string(),
        }
    }

    pub fn to_display(&self) -> String {
        join_addresses(&self.to)
    }

    pub fn cc_display(&self) -> String {
        join_addresses(&self.cc)
    }

    /// 本地时间 `2026-12-09 12:30`；缺失时给出占位符。
    pub fn date_local(&self) -> String {
        self.date
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "—".to_string())
    }

    /// 用于倒序排序：时间 > uid。
    pub fn sort_key(&self) -> (i64, u32) {
        let ts = self
            .date
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp())
            .unwrap_or(0);
        (ts, self.uid)
    }
}

pub fn join_addresses(addrs: &[Address]) -> String {
    addrs
        .iter()
        .map(Address::display)
        .collect::<Vec<_>>()
        .join(", ")
}

/// 附件元信息（不持有内容，按索引回到原始邮件取数据）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMeta {
    pub index: usize,
    pub name: String,
    pub mime: String,
    pub size: usize,
}

/// 解析后的邮件正文。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ParsedMessage {
    pub subject: String,
    pub from: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub date: Option<String>,
    pub message_id: Option<String>,
    /// 纯文本正文（HTML-only 邮件会由解析器转换）。
    pub text: String,
    /// 原始 HTML 正文（只有存在时才 Some）。
    pub html: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
}

impl ParsedMessage {
    pub fn has_attachments(&self) -> bool {
        !self.attachments.is_empty()
    }
}

/// 待发送/保存草稿的邮件。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComposeMessage {
    /// 逗号分隔的收件人。
    pub to: String,
    /// 逗号分隔的抄送。
    pub cc: String,
    pub subject: String,
    pub body: String,
    /// 本地附件路径。
    pub attachments: Vec<String>,
}

impl ComposeMessage {
    pub fn to_addresses(&self) -> Vec<Address> {
        crate::mime::parse_address_list(&self.to)
    }

    pub fn cc_addresses(&self) -> Vec<Address> {
        crate::mime::parse_address_list(&self.cc)
    }

    pub fn validate(&self) -> Result<(), String> {
        let to = self.to_addresses();
        if to.is_empty() {
            return Err("请至少填写一个收件人".to_string());
        }
        for addr in to.iter().chain(self.cc_addresses().iter()) {
            if !addr.addr.contains('@') || addr.addr.starts_with('@') || addr.addr.ends_with('@') {
                return Err(format!("收件人地址不合法：{}", addr.addr));
            }
            if addr.addr.contains(char::is_whitespace) {
                return Err(format!("收件人地址包含空格：{}", addr.addr));
            }
        }
        Ok(())
    }

    /// 列表页的简短描述，例如 `致 a@b.com：主题`。
    pub fn summary(&self) -> String {
        let subject = if self.subject.trim().is_empty() {
            "（无主题）"
        } else {
            self.subject.as_str()
        };
        format!("致 {}：{subject}", self.to.trim())
    }
}

/// 附件内容 + 文件名，交给 MIME 构建器。
#[derive(Debug, Clone, Default)]
pub struct OutgoingAttachment {
    pub file_name: String,
    pub data: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_display_with_and_without_name() {
        let with_name = Address::new(Some("  张三 ".into()), "a@b.com");
        assert_eq!(with_name.display(), "张三 <a@b.com>");
        let without = Address::address_only("c@d.com");
        assert_eq!(without.display(), "c@d.com");
    }

    #[test]
    fn folder_display_names_are_localized() {
        let mut f = Folder {
            name: "INBOX".into(),
            ..Default::default()
        };
        assert_eq!(f.display_name(), "收件箱");
        f.name = "Archive/2026".into();
        f.delimiter = Some('/');
        assert_eq!(f.display_name(), "2026");
        let mut sent = Folder {
            name: "Sent".into(),
            ..Default::default()
        };
        assert_eq!(sent.display_name(), "已发送");
        sent.name = "Custom".into();
        assert_eq!(sent.display_name(), "Custom");
    }

    #[test]
    fn compose_message_validates_addresses() {
        let mut compose = ComposeMessage {
            to: "张三 <a@b.com>, c@d.com".into(),
            ..Default::default()
        };
        assert!(compose.validate().is_ok());
        compose.to = "not-an-address".into();
        assert!(compose.validate().is_err());
        compose.to = "".into();
        assert!(compose.validate().is_err());
    }

    #[test]
    fn message_header_flags_and_sorting() {
        let header = MessageHeader {
            uid: 7,
            flags: vec!["\\Seen".into(), "\\Flagged".into()],
            date: Some("2026-12-09T04:00:00+00:00".into()),
            ..Default::default()
        };
        assert!(header.is_seen());
        assert!(header.is_flagged());
        assert_eq!(header.subject_or_placeholder(), "（无主题）");
        let (ts, uid) = header.sort_key();
        assert!(ts > 0);
        assert_eq!(uid, 7);
    }
}
