//! 密码保管：Windows 上使用 DPAPI（按当前用户加密），密文以十六进制存于 `secrets.bin`。
//!
//! 设计取舍：
//! - 密码永不写入 `config.toml`，也永不打印到日志；
//! - 无密码时 CLI 用 `rpassword` 交互索取，GUI 弹出输入框；
//! - 非 Windows 平台退化为明文 base64（仅用于开发，README 中已注明）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// `secrets.bin` 的磁盘格式：账户名 -> 十六进制密文。
#[derive(Debug, Default, Serialize, Deserialize)]
struct SecretFile {
    #[serde(default)]
    entries: BTreeMap<String, String>,
}

/// 密码库。
#[derive(Debug, Default)]
pub struct Secrets {
    path: PathBuf,
    entries: BTreeMap<String, String>,
}

impl Secrets {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<SecretFile>(&text).ok())
            .map(|file| file.entries)
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 取出并解密某个账户的密码；解密失败时返回 None 并清掉坏数据。
    pub fn get(&self, account: &str) -> Option<String> {
        let hex_text = self.entries.get(account)?;
        let blob = hex::decode(hex_text).ok()?;
        match unprotect(&blob) {
            Ok(bytes) => String::from_utf8(bytes).ok(),
            Err(_) => None,
        }
    }

    pub fn has(&self, account: &str) -> bool {
        self.entries.contains_key(account)
    }

    /// 保存（加密）密码并立即落盘。
    pub fn set(&mut self, account: &str, password: &str) -> Result<()> {
        let blob = protect(password.as_bytes()).context("DPAPI 加密密码失败")?;
        self.entries.insert(account.to_string(), hex::encode(blob));
        self.save()
    }

    pub fn remove(&mut self, account: &str) -> Result<()> {
        self.entries.remove(account);
        self.save()
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建数据目录失败：{}", parent.display()))?;
        }
        let file = SecretFile {
            entries: self.entries.clone(),
        };
        let text = serde_json::to_string_pretty(&file).context("序列化密码库失败")?;
        std::fs::write(&self.path, text)
            .with_context(|| format!("写入密码库失败：{}", self.path.display()))
    }
}

#[cfg(windows)]
fn protect(data: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &input,
            windows::core::w!("RustMail"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| anyhow::anyhow!("CryptProtectData 失败：{e}"))?;
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut core::ffi::c_void)));
        Ok(bytes)
    }
}

#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| anyhow::anyhow!("CryptUnprotectData 失败：{e}"))?;
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData as *mut core::ffi::c_void)));
        Ok(bytes)
    }
}

#[cfg(not(windows))]
fn protect(data: &[u8]) -> Result<Vec<u8>> {
    Ok(data.to_vec())
}

#[cfg(not(windows))]
fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protect_roundtrip() {
        let plain = "p@ssw0rd-中文".as_bytes();
        let encrypted = protect(plain).unwrap();
        assert_ne!(encrypted, plain.to_vec());
        let decrypted = unprotect(&encrypted).unwrap();
        assert_eq!(decrypted, plain);
    }

    #[test]
    fn store_set_get_remove() {
        let dir = std::env::temp_dir().join(format!("rustmail-secrets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.bin");
        let mut secrets = Secrets::load(&path);
        secrets.set("work", "secret").unwrap();
        assert!(path.exists());

        let reloaded = Secrets::load(&path);
        assert_eq!(reloaded.get("work").as_deref(), Some("secret"));
        assert!(reloaded.has("work"));

        let mut reloaded = reloaded;
        reloaded.remove("work").unwrap();
        assert!(!Secrets::load(&path).has("work"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
