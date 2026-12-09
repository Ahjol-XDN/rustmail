//! 邮件协议层：IMAP 收信、SMTP 发信、MIME 解析。

pub mod imap_client;
pub mod parse;
pub mod smtp;

use chrono::{DateTime, FixedOffset, Local};

/// 当前时间的 RFC3339 表示（本地时区）。
pub fn now_rfc3339() -> String {
    Local::now().to_rfc3339()
}

pub fn parse_rfc3339(text: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(text).ok()
}

/// RFC 3501 要求的 `INTERNALDATE` 格式，例如 `09-Dec-2026 14:30:00 +0800`。
pub fn to_rfc3501(dt: &DateTime<FixedOffset>) -> String {
    dt.format("%d-%b-%Y %H:%M:%S %z").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3501_formatting() {
        let dt = DateTime::parse_from_rfc3339("2026-12-09T14:30:05+08:00").unwrap();
        assert_eq!(to_rfc3501(&dt), "09-Dec-2026 14:30:05 +0800");
    }

    #[test]
    fn now_is_parseable() {
        let now = now_rfc3339();
        assert!(parse_rfc3339(&now).is_some());
    }
}
