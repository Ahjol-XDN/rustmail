//! 演示邮箱的内存存储：文件夹、UID、Flags、原始报文。

use std::collections::BTreeMap;

use chrono::{DateTime, FixedOffset};

use crate::mail::to_rfc3501;

/// 演示邮箱里的固定文件夹。
pub const FOLDERS: [&str; 5] = ["INBOX", "Sent", "Drafts", "Archive", "Trash"];

/// 一封演示邮件。
#[derive(Debug, Clone)]
pub struct DemoMessage {
    pub uid: u32,
    pub raw: Vec<u8>,
    pub flags: Vec<String>,
    /// RFC 3501 的 INTERNALDATE 文本。
    pub internal_date: String,
    pub size: usize,
}

impl DemoMessage {
    pub fn is_seen(&self) -> bool {
        self.flags.iter().any(|f| f.eq_ignore_ascii_case("\\Seen"))
    }

    pub fn is_deleted(&self) -> bool {
        self.flags
            .iter()
            .any(|f| f.eq_ignore_ascii_case("\\Deleted"))
    }

    /// 头部块（含结尾空行），用于 `BODY[HEADER]`。
    pub fn header_block(&self) -> Vec<u8> {
        match find_subslice(&self.raw, b"\r\n\r\n") {
            Some(pos) => self.raw[..pos + 4].to_vec(),
            None => {
                let mut head = self.raw.clone();
                head.extend_from_slice(b"\r\n\r\n");
                head
            }
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// 一个演示文件夹。
#[derive(Debug, Clone)]
pub struct DemoFolder {
    pub name: String,
    pub messages: Vec<DemoMessage>,
}

impl DemoFolder {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            messages: Vec::new(),
        }
    }

    pub fn unread(&self) -> u32 {
        self.messages.iter().filter(|m| !m.is_seen()).count() as u32
    }

    pub fn seq_of_uid(&self, uid: u32) -> Option<u32> {
        self.messages
            .iter()
            .position(|m| m.uid == uid)
            .map(|index| index as u32 + 1)
    }
}

/// 演示邮箱整体状态。
#[derive(Debug)]
pub struct Store {
    pub uid_validity: u32,
    pub next_uid: u32,
    pub folders: BTreeMap<String, DemoFolder>,
}

impl Store {
    pub fn empty() -> Self {
        let mut folders = BTreeMap::new();
        for name in FOLDERS {
            folders.insert(name.to_string(), DemoFolder::new(name));
        }
        Self {
            uid_validity: 1,
            next_uid: 1,
            folders,
        }
    }

    /// 追加一封邮件，返回分配的 UID。
    pub fn append(
        &mut self,
        folder: &str,
        raw: Vec<u8>,
        flags: &[String],
        date: Option<DateTime<FixedOffset>>,
    ) -> u32 {
        let uid = self.next_uid;
        self.next_uid += 1;
        let internal_date = date.unwrap_or_else(|| chrono::Local::now().fixed_offset());
        let message = DemoMessage {
            uid,
            size: raw.len(),
            raw,
            flags: flags.to_vec(),
            internal_date: to_rfc3501(&internal_date),
        };
        self.folders
            .entry(folder.to_string())
            .or_insert_with(|| DemoFolder::new(folder))
            .messages
            .push(message);
        uid
    }

    pub fn folder(&self, name: &str) -> Option<&DemoFolder> {
        self.folders.get(name)
    }

    pub fn messages(&self, folder: &str) -> &[DemoMessage] {
        self.folders
            .get(folder)
            .map(|f| f.messages.as_slice())
            .unwrap_or(&[])
    }

    /// 修改 Flags，返回修改后的 flags。
    pub fn set_flags(
        &mut self,
        folder: &str,
        uid: u32,
        add: &[String],
        remove: &[String],
    ) -> Option<Vec<String>> {
        let folder = self.folders.get_mut(folder)?;
        let message = folder.messages.iter_mut().find(|m| m.uid == uid)?;
        for flag in remove {
            message.flags.retain(|f| !f.eq_ignore_ascii_case(flag));
        }
        for flag in add {
            if !message.flags.iter().any(|f| f.eq_ignore_ascii_case(flag)) {
                message.flags.push(flag.clone());
            }
        }
        Some(message.flags.clone())
    }

    /// 清除 \Deleted 标记的邮件，返回被移除的 UID。
    pub fn expunge(&mut self, folder: &str, only: Option<&[u32]>) -> Vec<u32> {
        let Some(folder) = self.folders.get_mut(folder) else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        folder.messages.retain(|m| {
            let matches_scope = only.map(|uids| uids.contains(&m.uid)).unwrap_or(true);
            if m.is_deleted() && matches_scope {
                removed.push(m.uid);
                false
            } else {
                true
            }
        });
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_flags_and_expunge() {
        let mut store = Store::empty();
        let uid = store.append("INBOX", b"From: a@b.com\r\n\r\nhi\r\n".to_vec(), &[], None);
        assert_eq!(uid, 1);
        assert_eq!(store.messages("INBOX").len(), 1);
        assert_eq!(store.folders["INBOX"].unread(), 1);

        let flags = store
            .set_flags("INBOX", uid, &["\\Seen".into()], &[])
            .unwrap();
        assert_eq!(flags, vec!["\\Seen".to_string()]);
        assert_eq!(store.folders["INBOX"].unread(), 0);

        store
            .set_flags("INBOX", uid, &["\\Deleted".into()], &[])
            .unwrap();
        let removed = store.expunge("INBOX", None);
        assert_eq!(removed, vec![uid]);
        assert!(store.messages("INBOX").is_empty());
    }

    #[test]
    fn header_block_includes_blank_line() {
        let mut store = Store::empty();
        store.append(
            "INBOX",
            b"From: a@b.com\r\nSubject: hi\r\n\r\nbody".to_vec(),
            &[],
            None,
        );
        let header = store.messages("INBOX")[0].header_block();
        assert_eq!(
            String::from_utf8(header).unwrap(),
            "From: a@b.com\r\nSubject: hi\r\n\r\n"
        );
    }
}
