//! 本地缓存与草稿：JSON 文件，放在 `%APPDATA%\rustmail`（或 `RUSTMAIL_HOME`）下。

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::mail::now_rfc3339;
use crate::model::{ComposeMessage, MessageHeader};

/// 一个文件夹的缓存内容。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedFolder {
    pub account: String,
    pub folder: String,
    pub uid_validity: u32,
    pub fetched_at: String,
    pub messages: Vec<MessageHeader>,
}

/// 文件夹列表缓存（用于启动时秒开）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachedFolders {
    pub account: String,
    pub fetched_at: String,
    pub folders: Vec<crate::model::Folder>,
}

/// 列表缓存。
pub struct CacheStore {
    root: PathBuf,
}

impl CacheStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn account_dir(&self, account: &str) -> PathBuf {
        self.root.join(safe_name(account))
    }

    pub fn folder_path(&self, account: &str, folder: &str) -> PathBuf {
        self.account_dir(account)
            .join(format!("{}.json", safe_name(folder)))
    }

    pub fn load(&self, account: &str, folder: &str) -> Option<CachedFolder> {
        let text = std::fs::read_to_string(self.folder_path(account, folder)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, cached: &CachedFolder) -> Result<()> {
        let path = self.folder_path(&cached.account, &cached.folder);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建缓存目录失败：{}", parent.display()))?;
        }
        let text = serde_json::to_string(cached).context("序列化邮件列表缓存失败")?;
        std::fs::write(&path, text)
            .with_context(|| format!("写入邮件列表缓存失败：{}", path.display()))
    }

    pub fn load_folders(&self, account: &str) -> Option<CachedFolders> {
        let text = std::fs::read_to_string(self.account_dir(account).join("folders.json")).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_folders(&self, account: &str, folders: &[crate::model::Folder]) -> Result<()> {
        let dir = self.account_dir(account);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("创建缓存目录失败：{}", dir.display()))?;
        let cached = CachedFolders {
            account: account.to_string(),
            fetched_at: now_rfc3339(),
            folders: folders.to_vec(),
        };
        let text = serde_json::to_string(&cached).context("序列化文件夹缓存失败")?;
        std::fs::write(dir.join("folders.json"), text).context("写入文件夹缓存失败")
    }

    pub fn clear_account(&self, account: &str) -> Result<()> {
        let dir = self.account_dir(account);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)
                .with_context(|| format!("清空缓存目录失败：{}", dir.display()))?;
        }
        Ok(())
    }
}

/// 草稿存储。
pub struct DraftStore {
    root: PathBuf,
}

impl DraftStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn save(&self, account: &str, compose: &ComposeMessage) -> Result<PathBuf> {
        let dir = self.root.join(safe_name(account));
        std::fs::create_dir_all(&dir).context("创建草稿目录失败")?;
        let path = dir.join(format!("{}.json", uuid::Uuid::new_v4().simple()));
        let text = serde_json::to_string_pretty(compose).context("序列化草稿失败")?;
        std::fs::write(&path, text).with_context(|| format!("写入草稿失败：{}", path.display()))?;
        Ok(path)
    }

    pub fn list(&self, account: &str) -> Vec<(PathBuf, ComposeMessage)> {
        let dir = self.root.join(safe_name(account));
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut drafts = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(compose) = serde_json::from_str::<ComposeMessage>(&text) {
                    drafts.push((path, compose));
                }
            }
        }
        drafts.sort_by(|a, b| b.0.cmp(&a.0));
        drafts
    }

    pub fn remove(&self, path: &Path) -> Result<()> {
        std::fs::remove_file(path).with_context(|| format!("删除草稿失败：{}", path.display()))
    }
}

/// 把任意名字变成安全文件名：保留字母数字与 `-_.`，其余替换为 `_`，并附加短哈希防冲突。
fn safe_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let hash = short_hash(name);
    if sanitized.is_empty() {
        hash
    } else {
        format!("{sanitized}-{hash}")
    }
}

fn short_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", hash as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Folder, MessageHeader};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rustmail-cache-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn caches_messages_roundtrip() {
        let root = temp_root("msgs");
        let cache = CacheStore::new(&root);
        let cached = CachedFolder {
            account: "work".into(),
            folder: "INBOX".into(),
            uid_validity: 3,
            fetched_at: now_rfc3339(),
            messages: vec![MessageHeader {
                uid: 42,
                subject: "你好".into(),
                ..Default::default()
            }],
        };
        cache.save(&cached).unwrap();
        let loaded = cache.load("work", "INBOX").expect("cache hit");
        assert_eq!(loaded.messages[0].uid, 42);
        assert_eq!(loaded.messages[0].subject, "你好");
        assert!(cache.load("work", "Missing").is_none());
        cache.clear_account("work").unwrap();
        assert!(cache.load("work", "INBOX").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn caches_folders() {
        let root = temp_root("folders");
        let cache = CacheStore::new(&root);
        let folders = vec![Folder {
            name: "INBOX".into(),
            ..Default::default()
        }];
        cache.save_folders("work", &folders).unwrap();
        let loaded = cache.load_folders("work").unwrap();
        assert_eq!(loaded.folders.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn drafts_save_list_remove() {
        let root = temp_root("drafts");
        let store = DraftStore::new(&root);
        let compose = ComposeMessage {
            to: "a@b.com".into(),
            subject: "草稿".into(),
            body: "内容".into(),
            ..Default::default()
        };
        let path = store.save("work", &compose).unwrap();
        let drafts = store.list("work");
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].1.subject, "草稿");
        store.remove(&path).unwrap();
        assert!(store.list("work").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unsafe_folder_names_become_safe() {
        let safe = safe_name("Archive/2026: 中文");
        assert!(!safe.contains('/'));
        assert!(!safe.contains(':'));
        assert_eq!(safe, safe_name("Archive/2026: 中文"));
    }
}
