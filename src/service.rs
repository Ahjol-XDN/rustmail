//! 业务门面：统一 CLI / MCP / GUI 使用的邮件操作，含会话复用与本地缓存。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{anyhow, Context, Result};

use crate::config::{Account, Config, TlsMode};
use crate::demo::{demo_account, DemoServer, DEMO_ACCOUNT};
use crate::mail::imap_client::ImapConnection;
use crate::mail::now_rfc3339;
use crate::mail::parse::{self, ParsedMessage};
use crate::mail::smtp::SmtpClient;
use crate::mime::{build_message, BuildParams};
use crate::model::ComposeMessage;
use crate::model::{Folder, MessageHeader, OutgoingAttachment};
use crate::secrets::Secrets;
use crate::store::{CacheStore, CachedFolder, DraftStore};

/// 发信结果。
#[derive(Debug, Clone)]
pub struct SendOutcome {
    pub summary: String,
    pub recipients: Vec<String>,
    pub used_tls: TlsMode,
    /// 邮件已发出但归档失败等非致命提示。
    pub warning: Option<String>,
}

/// 取回的完整邮件。
#[derive(Debug, Clone)]
pub struct FetchedMessage {
    pub raw: Vec<u8>,
    pub parsed: ParsedMessage,
}

/// 邮件服务（配置 + 密码库 + 会话池 + 缓存）。
pub struct MailService {
    home: PathBuf,
    config: Config,
    secrets: Secrets,
    cache: CacheStore,
    drafts: DraftStore,
    sessions: Mutex<HashMap<String, ImapConnection>>,
    /// demo 模式下由服务持有服务器，保证生命周期覆盖会话池。
    demo: Option<DemoServer>,
}

impl MailService {
    /// 从数据目录打开（读取 config.toml 与 secrets.bin）。
    pub fn open(home: impl Into<PathBuf>) -> Result<Self> {
        let home = home.into();
        let config = Config::load(&home.join("config.toml"))?;
        let secrets = Secrets::load(home.join("secrets.bin"));
        Ok(Self {
            cache: CacheStore::new(home.join("cache")),
            drafts: DraftStore::new(home.join("drafts")),
            home,
            config,
            secrets,
            sessions: Mutex::new(HashMap::new()),
            demo: None,
        })
    }

    /// 演示模式：启动内置 mock 服务器，并把唯一的 `demo` 账户放进内存配置。
    pub fn demo() -> Result<Self> {
        let server = DemoServer::start()?;
        let account = server.account();
        let home = std::env::temp_dir().join("rustmail-demo-home");
        let mut service = Self::open(home)?;
        service.config.accounts = vec![account];
        service.demo = Some(server);
        Ok(service)
    }

    /// 演示模式：使用指定端口（便于外部客户端连接）。
    pub fn demo_on_ports(imap_port: u16, smtp_port: u16) -> Result<Self> {
        let server = DemoServer::start_on(imap_port, smtp_port)?;
        let account = server.account();
        let mut service = Self::open(std::env::temp_dir().join("rustmail-demo-home"))?;
        service.config.accounts = vec![account];
        service.demo = Some(server);
        Ok(service)
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// 配置文件路径（用于提示用户）。
    pub fn config_path_display(&self) -> String {
        self.home.join("config.toml").display().to_string()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    pub fn accounts(&self) -> &[Account] {
        &self.config.accounts
    }

    pub fn account(&self, name: &str) -> Result<&Account> {
        self.config.account(name)
    }

    pub fn cache(&self) -> &CacheStore {
        &self.cache
    }

    pub fn drafts(&self) -> &DraftStore {
        &self.drafts
    }

    pub fn demo_server(&self) -> Option<&DemoServer> {
        self.demo.as_ref()
    }

    /// 演示账户名。
    pub fn demo_account_name(&self) -> Option<&'static str> {
        self.demo.as_ref().map(|_| DEMO_ACCOUNT)
    }

    /// 取账户密码：环境变量 > DPAPI 密码库 > 本地演示服务器（免密码）。
    pub fn password(&self, account: &Account) -> Result<String> {
        let env_key = format!(
            "RUSTMAIL_PASSWORD_{}",
            account
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                })
                .collect::<String>()
        );
        for key in [env_key.as_str(), "RUSTMAIL_PASSWORD"] {
            if let Ok(value) = std::env::var(key) {
                if !value.is_empty() {
                    return Ok(value);
                }
            }
        }
        if let Some(value) = self.secrets.get(&account.name) {
            return Ok(value);
        }
        if is_loopback(&account.imap.host) {
            return Ok(String::new());
        }
        Err(anyhow!(
            "账户 {} 没有可用密码：请在设置里填写、运行 `rustmail accounts add` 重新保存，或设置环境变量 {env_key}",
            account.name
        ))
    }

    /// 保存（并立即落盘）账户密码。
    pub fn set_password(&mut self, account_name: &str, password: &str) -> Result<()> {
        self.secrets.set(account_name, password)
    }

    pub fn has_password(&self, account_name: &str) -> bool {
        self.secrets.has(account_name)
    }

    pub fn upsert_account(&mut self, account: Account, password: Option<&str>) -> Result<()> {
        self.config.upsert_account(account.clone())?;
        self.save_config()?;
        if let Some(password) = password {
            self.set_password(&account.name, password)?;
        }
        Ok(())
    }

    pub fn remove_account(&mut self, name: &str) -> Result<()> {
        if !self.config.remove_account(name) {
            return Err(anyhow!("找不到账户 {name}"));
        }
        self.save_config()?;
        let _ = self.secrets.remove(name);
        let _ = self.cache.clear_account(name);
        Ok(())
    }

    pub fn save_config(&self) -> Result<()> {
        self.config.save(&self.home.join("config.toml"))
    }

    /// 借用一个 IMAP 会话；连接失效时自动重连一次。
    pub fn with_imap<T>(
        &self,
        account_name: &str,
        mut action: impl FnMut(&mut ImapConnection) -> Result<T>,
    ) -> Result<T> {
        let account = self.account(account_name)?.clone();
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());

        if let Some(mut connection) = guard.remove(account_name) {
            match action(&mut connection) {
                Ok(value) => {
                    guard.insert(account_name.to_string(), connection);
                    return Ok(value);
                }
                Err(err) if is_connection_error(&err) => {
                    // 连接已失效：丢掉后重连一次
                }
                Err(err) => {
                    guard.insert(account_name.to_string(), connection);
                    return Err(err);
                }
            }
        }

        let password = self.password(&account)?;
        let mut connection = ImapConnection::connect(&account, &password)
            .with_context(|| format!("连接账户 {} 的 IMAP 服务器失败", account.name))?;
        let result = action(&mut connection);
        if result.is_ok() {
            guard.insert(account_name.to_string(), connection);
        }
        result
    }

    pub fn list_folders(&self, account_name: &str) -> Result<Vec<Folder>> {
        let mut folders = self.with_imap(account_name, |conn| conn.list_folders())?;
        // 补上未读数
        for folder in folders.iter_mut() {
            if let Ok(Some((unread, total))) =
                self.with_imap(account_name, |conn| Ok(conn.folder_counts(&folder.name)))
            {
                folder.unread = Some(unread);
                folder.total = Some(total);
            }
        }
        let _ = self.cache.save_folders(account_name, &folders);
        Ok(folders)
    }

    /// 列出邮件头；`query` 走服务器端 SUBJECT 搜索。
    pub fn list_messages(
        &self,
        account_name: &str,
        folder: &str,
        limit: usize,
        offset: usize,
        unread_only: bool,
        query: Option<&str>,
    ) -> Result<Vec<MessageHeader>> {
        let limit = limit.max(1);
        let fetch_limit = limit.saturating_add(offset);
        let query = query.map(|q| q.to_string());
        let (messages, uid_validity) = self.with_imap(account_name, |conn| {
            conn.fetch_headers(folder, fetch_limit, query.as_deref())
        })?;

        let _ = self.cache.save(&CachedFolder {
            account: account_name.to_string(),
            folder: folder.to_string(),
            uid_validity,
            fetched_at: now_rfc3339(),
            messages: messages.clone(),
        });

        let filtered: Vec<MessageHeader> = messages
            .into_iter()
            .filter(|m| !unread_only || !m.is_seen())
            .skip(offset)
            .take(limit)
            .collect();
        Ok(filtered)
    }

    /// 用本地缓存快速展示（离线/加载中）。
    pub fn cached_messages(&self, account_name: &str, folder: &str) -> Option<CachedFolder> {
        self.cache.load(account_name, folder)
    }

    pub fn fetch_message(
        &self,
        account_name: &str,
        folder: &str,
        uid: u32,
    ) -> Result<FetchedMessage> {
        let raw = self.with_imap(account_name, |conn| {
            conn.select(folder)?;
            conn.fetch_raw(uid)
        })?;
        let parsed = parse::parse_message(&raw);
        Ok(FetchedMessage { raw, parsed })
    }

    pub fn set_seen(&self, account_name: &str, folder: &str, uid: u32, seen: bool) -> Result<()> {
        self.with_imap(account_name, |conn| {
            conn.select(folder)?;
            conn.set_seen(uid, seen)
        })
    }

    pub fn delete(&self, account_name: &str, folder: &str, uid: u32, expunge: bool) -> Result<()> {
        self.with_imap(account_name, |conn| {
            conn.select(folder)?;
            conn.delete(uid, expunge)
        })
    }

    /// 发送邮件并把副本追加到「已发送」。
    pub fn send(&self, account_name: &str, compose: &ComposeMessage) -> Result<SendOutcome> {
        compose.validate().map_err(|err| anyhow!(err))?;
        let account = self.account(account_name)?.clone();
        let password = self.password(&account)?;

        let mut attachments = Vec::new();
        for path in &compose.attachments {
            let data = std::fs::read(path)
                .with_context(|| format!("读取附件失败：{path}（文件不存在或不可读）"))?;
            let file_name = std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("attachment")
                .to_string();
            attachments.push(OutgoingAttachment { file_name, data });
        }

        let from = account.from_address();
        let to = compose.to_addresses();
        let cc = compose.cc_addresses();
        let mut params = BuildParams::new(&from, &to, &compose.subject, &compose.body);
        params.cc = &cc;
        params.attachments = &attachments;
        let raw = build_message(&params);

        let recipients: Vec<String> = to.iter().chain(cc.iter()).map(|a| a.addr.clone()).collect();
        let username = account.smtp.effective_username(&account.email);
        let mut smtp = SmtpClient::connect(&account.smtp, &username, &password)
            .context("连接 SMTP 服务器失败")?;
        smtp.send(&account.email, &recipients, &raw)
            .context("发送邮件失败")?;
        smtp.quit();

        let mut warning = None;
        if let Err(err) =
            self.with_imap(account_name, |conn| conn.append(&account.sent_folder, &raw))
        {
            warning = Some(format!(
                "邮件已发出，但保存副本到「{}」失败：{err}",
                account.sent_folder
            ));
        }

        Ok(SendOutcome {
            summary: compose.summary(),
            recipients,
            used_tls: account.smtp.tls,
            warning,
        })
    }

    /// 保存附件到本地路径。
    pub fn save_attachment(
        &self,
        account_name: &str,
        folder: &str,
        uid: u32,
        index: usize,
        out: &Path,
    ) -> Result<PathBuf> {
        let raw = self.with_imap(account_name, |conn| {
            conn.select(folder)?;
            conn.fetch_raw(uid)
        })?;
        let data = parse::attachment_data(&raw, index)
            .ok_or_else(|| anyhow!("第 {} 个附件不存在", index + 1))?;
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("创建目录失败：{}", parent.display()))?;
        }
        std::fs::write(out, data).with_context(|| format!("保存附件失败：{}", out.display()))?;
        Ok(out.to_path_buf())
    }

    /// 连接测试：IMAP 登录 + SMTP EHLO（含认证）。
    pub fn test_connection(&self, account_name: &str) -> Result<String> {
        let account = self.account(account_name)?.clone();
        let password = self.password(&account)?;
        let mut conn = ImapConnection::connect(&account, &password).with_context(|| {
            format!(
                "IMAP 连接失败（{}:{}）",
                account.imap.host, account.imap.port
            )
        })?;
        let folders = conn.list_folders().context("IMAP 列文件夹失败")?;
        conn.logout();

        let username = account.smtp.effective_username(&account.email);
        SmtpClient::connect(&account.smtp, &username, &password).with_context(|| {
            format!(
                "SMTP 连接失败（{}:{}）",
                account.smtp.host, account.smtp.port
            )
        })?;
        Ok(format!(
            "IMAP 正常（{} 个文件夹），SMTP 正常",
            folders.len()
        ))
    }
}

impl Drop for MailService {
    fn drop(&mut self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            for (_, mut conn) in sessions.drain() {
                conn.logout();
            }
        }
    }
}

fn is_loopback(host: &str) -> bool {
    host == "127.0.0.1" || host == "localhost" || host == "::1"
}

fn is_connection_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        let text = cause.to_string();
        text.contains("连接已断开")
            || text.contains("网络错误")
            || text.contains("连接被服务器关闭")
            || text.contains("读取 IMAP 欢迎语失败")
            || text.contains("Broken pipe")
            || text.contains("连接重置")
    })
}

/// 供测试/演示使用：把演示账户写进内存配置。
pub fn demo_service_for_tests() -> Result<MailService> {
    let mut service = MailService::open(std::env::temp_dir().join("rustmail-test-home"))?;
    service.config.accounts = vec![demo_account(1143, 1025)];
    Ok(service)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_prefers_env_then_loopback() {
        let service = MailService::open(std::env::temp_dir().join("rustmail-svc-test")).unwrap();
        let mut account = demo_account(1143, 1025);
        // 本机地址允许空密码（演示服务器）
        assert_eq!(service.password(&account).unwrap(), "");

        account.imap.host = "imap.example.com".into();
        assert!(service.password(&account).is_err());
    }

    #[test]
    fn detects_connection_errors() {
        assert!(is_connection_error(&anyhow!("连接已断开")));
        assert!(is_connection_error(&anyhow!("网络错误：broken pipe")));
        assert!(!is_connection_error(&anyhow!("服务器拒绝")));
    }

    #[test]
    fn loopback_detection() {
        assert!(is_loopback("127.0.0.1"));
        assert!(is_loopback("localhost"));
        assert!(!is_loopback("imap.example.com"));
    }
}
