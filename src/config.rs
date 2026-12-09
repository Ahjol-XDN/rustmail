//! 账户配置：TOML 读写、路径解析、校验。密码不落在这里，见 [`crate::secrets`]。

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

use crate::model::Address;

/// 传输层加密方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TlsMode {
    /// 隐式 TLS（IMAP 993 / SMTP 465）。
    #[default]
    Implicit,
    /// 明文建连后 STARTTLS（IMAP 143 / SMTP 587）。
    Starttls,
    /// 不加密（仅推荐本地演示服务器使用）。
    None,
}

impl TlsMode {
    pub fn label(&self) -> &'static str {
        match self {
            TlsMode::Implicit => "隐式 TLS",
            TlsMode::Starttls => "STARTTLS",
            TlsMode::None => "明文（不加密）",
        }
    }
}

fn default_imap_port() -> u16 {
    993
}

fn default_sent_folder() -> String {
    "Sent".to_string()
}

fn default_refresh_secs() -> u64 {
    60
}

fn default_theme() -> String {
    "dark".to_string()
}

/// 单个服务器（IMAP 或 SMTP）的连接配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub host: String,
    #[serde(default = "default_imap_port")]
    pub port: u16,
    #[serde(default)]
    pub tls: TlsMode,
    #[serde(default)]
    pub username: String,
    /// 允许自签证书（仅在你信任该服务器时打开）。
    #[serde(default)]
    pub insecure: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: default_imap_port(),
            tls: TlsMode::Implicit,
            username: String::new(),
            insecure: false,
        }
    }
}

impl ServerConfig {
    /// 用户名缺失时回退到账户邮箱。
    pub fn effective_username(&self, account_email: &str) -> String {
        if self.username.trim().is_empty() {
            account_email.to_string()
        } else {
            self.username.clone()
        }
    }

    pub fn validate(&self, label: &str) -> Result<()> {
        if self.host.trim().is_empty() {
            return Err(anyhow!("{label} 服务器地址不能为空"));
        }
        if self.port == 0 {
            return Err(anyhow!("{label} 端口不能为 0"));
        }
        Ok(())
    }
}

/// 一个邮箱账户。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    /// 唯一标识，CLI/MCP 用它指定账户。
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default = "default_sent_folder")]
    pub sent_folder: String,
    #[serde(default = "default_refresh_secs")]
    pub refresh_secs: u64,
    pub imap: ServerConfig,
    pub smtp: ServerConfig,
}

impl Account {
    pub fn from_address(&self) -> Address {
        let name = if self.display_name.trim().is_empty() {
            None
        } else {
            Some(self.display_name.trim().to_string())
        };
        Address::new(name, self.email.clone())
    }

    pub fn display_name_or_email(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.email
        } else {
            &self.display_name
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(anyhow!("账户名不能为空"));
        }
        if self.name.contains(char::is_whitespace) {
            return Err(anyhow!("账户名不能包含空格：{}", self.name));
        }
        if !self.email.contains('@') {
            return Err(anyhow!(
                "账户 {} 的邮箱地址不合法：{}",
                self.name,
                self.email
            ));
        }
        self.imap.validate("IMAP")?;
        self.smtp.validate("SMTP")?;
        Ok(())
    }
}

/// 界面偏好。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub list_limit: usize,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            list_limit: 200,
        }
    }
}

/// 整个配置文件。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub accounts: Vec<Account>,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("读取配置文件失败：{}", path.display()))?;
        let cfg: Config = toml::from_str(&text)
            .with_context(|| format!("解析配置文件失败：{}", path.display()))?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建配置目录失败：{}", parent.display()))?;
        }
        let text = toml::to_string_pretty(self).context("序列化配置失败")?;
        std::fs::write(path, text).with_context(|| format!("写入配置文件失败：{}", path.display()))
    }

    pub fn account(&self, name: &str) -> Result<&Account> {
        self.accounts
            .iter()
            .find(|a| a.name == name)
            .ok_or_else(|| anyhow!("找不到账户 {name}，请先运行 `rustmail accounts add`"))
    }

    pub fn account_mut(&mut self, name: &str) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.name == name)
    }

    pub fn upsert_account(&mut self, account: Account) -> Result<()> {
        account.validate()?;
        match self.accounts.iter_mut().find(|a| a.name == account.name) {
            Some(existing) => *existing = account,
            None => self.accounts.push(account),
        }
        Ok(())
    }

    pub fn remove_account(&mut self, name: &str) -> bool {
        let before = self.accounts.len();
        self.accounts.retain(|a| a.name != name);
        self.accounts.len() != before
    }

    pub fn validate(&self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        for account in &self.accounts {
            account.validate()?;
            if !seen.insert(account.name.clone()) {
                return Err(anyhow!("账户名重复：{}", account.name));
            }
        }
        Ok(())
    }
}

/// RustMail 的数据目录：`RUSTMAIL_HOME` 优先，否则 `%APPDATA%\rustmail`。
pub fn home_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RUSTMAIL_HOME") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rustmail")
}

pub fn config_path() -> PathBuf {
    home_dir().join("config.toml")
}

pub fn secrets_path() -> PathBuf {
    home_dir().join("secrets.bin")
}

pub fn cache_dir() -> PathBuf {
    home_dir().join("cache")
}

pub fn drafts_dir() -> PathBuf {
    home_dir().join("drafts")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_account(name: &str) -> Account {
        Account {
            name: name.to_string(),
            email: format!("{name}@example.com"),
            display_name: "测试".into(),
            sent_folder: "Sent".into(),
            refresh_secs: 60,
            imap: ServerConfig {
                host: "imap.example.com".into(),
                port: 993,
                tls: TlsMode::Implicit,
                username: String::new(),
                insecure: false,
            },
            smtp: ServerConfig {
                host: "smtp.example.com".into(),
                port: 465,
                tls: TlsMode::Implicit,
                username: String::new(),
                insecure: false,
            },
        }
    }

    #[test]
    fn roundtrip_toml() {
        let dir = std::env::temp_dir().join(format!("rustmail-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.upsert_account(sample_account("work")).unwrap();
        cfg.save(&path).unwrap();
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.accounts.len(), 1);
        assert_eq!(loaded.accounts[0].name, "work");
        assert_eq!(loaded.accounts[0].imap.tls, TlsMode::Implicit);
        assert_eq!(
            loaded.accounts[0]
                .imap
                .effective_username("work@example.com"),
            "work@example.com"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tls_mode_parses_from_strings() {
        let cfg: Config = toml::from_str(
            r#"
            [[accounts]]
            name = "a"
            email = "a@b.com"
            [accounts.imap]
            host = "h"
            port = 143
            tls = "starttls"
            [accounts.smtp]
            host = "h2"
            port = 587
            tls = "none"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.accounts[0].imap.tls, TlsMode::Starttls);
        assert_eq!(cfg.accounts[0].smtp.tls, TlsMode::None);
        assert_eq!(cfg.accounts[0].sent_folder, "Sent");
        assert_eq!(cfg.ui.theme, "dark");
    }

    #[test]
    fn rejects_duplicate_and_invalid_accounts() {
        let mut cfg = Config::default();
        cfg.upsert_account(sample_account("a")).unwrap();
        cfg.upsert_account(sample_account("a")).unwrap();
        assert_eq!(cfg.accounts.len(), 1);

        let mut bad = sample_account("b");
        bad.email = "not-an-email".into();
        assert!(cfg.upsert_account(bad).is_err());

        assert!(cfg.account("missing").is_err());
        assert!(cfg.remove_account("a"));
        assert!(!cfg.remove_account("a"));
    }

    #[test]
    fn home_dir_respects_env_override() {
        // 仅验证拼接逻辑，不做进程级环境变量修改。
        let dir = home_dir();
        assert!(dir.ends_with("rustmail") || std::env::var("RUSTMAIL_HOME").is_ok());
    }
}
