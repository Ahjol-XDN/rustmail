//! MCP（Model Context Protocol）服务器：把邮箱能力暴露成工具给 AI 代理调用。
//!
//! 传输：stdio（stdout 只输出协议数据，日志一律走 stderr）。
//! 安全：`--read-only` 时拒绝发信/删除/标记等写操作；删除类工具带 destructive 提示。

use std::path::PathBuf;
use std::sync::Arc;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router, ServiceExt};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::service::MailService;

/// MCP 服务器实例。
#[derive(Clone)]
pub struct MailMcp {
    service: Arc<MailService>,
    read_only: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AccountArgs {
    /// 账户名（见 list_accounts）
    pub account: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListMessagesArgs {
    /// 账户名
    pub account: String,
    /// 文件夹名，例如 INBOX / Sent
    pub folder: String,
    /// 最多返回多少封（默认 20，上限 200）
    pub limit: Option<usize>,
    /// 跳过前面多少封
    pub offset: Option<usize>,
    /// 只看未读
    pub unread_only: Option<bool>,
    /// 按主题关键词过滤（服务器端 SEARCH SUBJECT）
    pub query: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MessageArgs {
    pub account: String,
    pub folder: String,
    /// 邮件的 UID（来自 list_messages）
    pub uid: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SearchArgs {
    pub account: String,
    pub folder: String,
    /// 主题关键词
    pub query: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SendArgs {
    pub account: String,
    /// 收件人，多个用逗号分隔；支持 `张三 <a@b.com>` 形式
    pub to: String,
    /// 抄送，多个用逗号分隔
    pub cc: Option<String>,
    pub subject: String,
    /// 纯文本正文
    pub body: String,
    /// 本地附件绝对路径列表
    pub attachments: Option<Vec<PathBuf>>,
    /// 只做校验、不真正投递
    pub dry_run: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MarkArgs {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    /// true 标记已读，false 标记未读
    pub seen: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteArgs {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    /// 是否立即彻底删除（EXPUNGE）
    pub expunge: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveAttachmentArgs {
    pub account: String,
    pub folder: String,
    pub uid: u32,
    /// 附件序号，从 0 开始（见 get_message 的附件列表）
    pub index: usize,
    /// 保存目录
    pub directory: String,
}

async fn blocking<T, F>(service: Arc<MailService>, action: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&MailService) -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(move || action(&service))
        .await
        .map_err(|err| format!("内部任务执行失败：{err}"))?
}

impl MailMcp {
    fn reject_if_read_only(&self, operation: &str) -> Result<(), String> {
        if self.read_only {
            Err(format!(
                "当前以只读模式运行（--read-only），已拒绝操作：{operation}"
            ))
        } else {
            Ok(())
        }
    }
}

#[tool_router(server_handler)]
impl MailMcp {
    #[tool(
        description = "列出已配置的邮箱账户（名称、邮箱地址、IMAP/SMTP 服务器、是否已保存密码）"
    )]
    async fn list_accounts(&self) -> Result<String, String> {
        let accounts: Vec<serde_json::Value> = self
            .service
            .accounts()
            .iter()
            .map(|account| {
                json!({
                    "name": account.name,
                    "email": account.email,
                    "display_name": account.display_name,
                    "imap": { "host": account.imap.host, "port": account.imap.port, "tls": tls_label(account.imap.tls) },
                    "smtp": { "host": account.smtp.host, "port": account.smtp.port, "tls": tls_label(account.smtp.tls) },
                    "sent_folder": account.sent_folder,
                    "has_password": self.service.has_password(&account.name),
                })
            })
            .collect();
        Ok(serde_json::to_string_pretty(&json!({ "accounts": accounts })).unwrap_or_default())
    }

    #[tool(description = "列出账户的 IMAP 文件夹及其邮件数/未读数")]
    async fn list_folders(
        &self,
        Parameters(args): Parameters<AccountArgs>,
    ) -> Result<String, String> {
        let service = self.service.clone();
        let folders = blocking(service, move |service| {
            let folders = service
                .list_folders(&args.account)
                .map_err(|err| format!("{err:#}"))?;
            Ok(folders)
        })
        .await?;
        let rendered: Vec<serde_json::Value> = folders
            .iter()
            .map(|folder| {
                json!({
                    "name": folder.name,
                    "display_name": folder.display_name(),
                    "unread": folder.unread,
                    "total": folder.total,
                })
            })
            .collect();
        Ok(serde_json::to_string_pretty(&json!({ "folders": rendered })).unwrap_or_default())
    }

    #[tool(
        description = "列出某个文件夹的邮件头（最新优先），返回 UID、主题、发件人、日期、是否未读"
    )]
    async fn list_messages(
        &self,
        Parameters(args): Parameters<ListMessagesArgs>,
    ) -> Result<String, String> {
        let service = self.service.clone();
        let result = blocking(service, move |service| {
            let messages = service
                .list_messages(
                    &args.account,
                    &args.folder,
                    args.limit.unwrap_or(20).clamp(1, 200),
                    args.offset.unwrap_or(0),
                    args.unread_only.unwrap_or(false),
                    args.query.as_deref(),
                )
                .map_err(|err| format!("{err:#}"))?;
            Ok(messages)
        })
        .await?;
        let rendered: Vec<serde_json::Value> = result.iter().map(header_json).collect();
        Ok(serde_json::to_string_pretty(&json!({ "messages": rendered })).unwrap_or_default())
    }

    #[tool(description = "读取一封邮件的纯文本正文、头部信息与附件清单")]
    async fn get_message(
        &self,
        Parameters(args): Parameters<MessageArgs>,
    ) -> Result<String, String> {
        let service = self.service.clone();
        let account_name = args.account.clone();
        let folder = args.folder.clone();
        let uid = args.uid;
        let fetched = blocking(service, move |service| {
            service
                .fetch_message(&account_name, &folder, uid)
                .map_err(|err| format!("{err:#}"))
        })
        .await?;
        let parsed = fetched.parsed;
        let attachments: Vec<serde_json::Value> = parsed
            .attachments
            .iter()
            .map(|attachment| {
                json!({
                    "index": attachment.index,
                    "name": attachment.name,
                    "mime": attachment.mime,
                    "size": attachment.size,
                })
            })
            .collect();
        Ok(serde_json::to_string_pretty(&json!({
            "account": args.account,
            "folder": args.folder,
            "uid": args.uid,
            "subject": parsed.subject,
            "from": parsed.from.iter().map(|a| a.display()).collect::<Vec<_>>(),
            "to": parsed.to.iter().map(|a| a.display()).collect::<Vec<_>>(),
            "cc": parsed.cc.iter().map(|a| a.display()).collect::<Vec<_>>(),
            "date": parsed.date,
            "message_id": parsed.message_id,
            "has_html": parsed.html.is_some(),
            "text": parsed.text,
            "attachments": attachments,
        }))
        .unwrap_or_default())
    }

    #[tool(description = "按主题关键词在指定文件夹内搜索邮件")]
    async fn search_messages(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<String, String> {
        let service = self.service.clone();
        let messages = blocking(service, move |service| {
            let messages = service
                .list_messages(
                    &args.account,
                    &args.folder,
                    args.limit.unwrap_or(50).clamp(1, 200),
                    0,
                    false,
                    Some(&args.query),
                )
                .map_err(|err| format!("{err:#}"))?;
            Ok(messages)
        })
        .await?;
        let rendered: Vec<serde_json::Value> = messages.iter().map(header_json).collect();
        Ok(serde_json::to_string_pretty(&json!({ "messages": rendered })).unwrap_or_default())
    }

    #[tool(
        description = "发送纯文本邮件（可带本地附件），并把副本保存到已发送",
        annotations(title = "发送邮件", destructive_hint = false, open_world_hint = true)
    )]
    async fn send_message(&self, Parameters(args): Parameters<SendArgs>) -> Result<String, String> {
        self.reject_if_read_only("send_message")?;
        let dry_run = args.dry_run.unwrap_or(false);
        let compose = crate::model::ComposeMessage {
            to: args.to.clone(),
            cc: args.cc.clone().unwrap_or_default(),
            subject: args.subject.clone(),
            body: args.body.clone(),
            attachments: args
                .attachments
                .iter()
                .flatten()
                .map(|path| path.display().to_string())
                .collect(),
        };
        compose.validate()?;
        if dry_run {
            return Ok(serde_json::to_string_pretty(&json!({
                "dry_run": true,
                "would_send": compose.summary(),
                "recipients": compose.to_addresses().iter().map(|a| a.addr.clone()).collect::<Vec<_>>(),
            }))
            .unwrap_or_default());
        }
        let service = self.service.clone();
        let outcome = blocking(service, move |service| {
            service
                .send(&args.account, &compose)
                .map_err(|err| format!("{err:#}"))
        })
        .await?;
        Ok(serde_json::to_string_pretty(&json!({
            "sent": true,
            "summary": outcome.summary,
            "recipients": outcome.recipients,
            "tls": tls_label(outcome.used_tls),
            "warning": outcome.warning,
        }))
        .unwrap_or_default())
    }

    #[tool(description = "标记邮件为已读或未读")]
    async fn mark_message(&self, Parameters(args): Parameters<MarkArgs>) -> Result<String, String> {
        self.reject_if_read_only("mark_message")?;
        let service = self.service.clone();
        blocking(service, move |service| {
            service
                .set_seen(&args.account, &args.folder, args.uid, args.seen)
                .map_err(|err| format!("{err:#}"))
        })
        .await?;
        Ok(json!({ "ok": true, "uid": args.uid, "seen": args.seen }).to_string())
    }

    #[tool(
        description = "删除邮件（先打 \\Deleted 标记，可选择立即彻底删除）",
        annotations(title = "删除邮件", destructive_hint = true)
    )]
    async fn delete_message(
        &self,
        Parameters(args): Parameters<DeleteArgs>,
    ) -> Result<String, String> {
        self.reject_if_read_only("delete_message")?;
        let expunge = args.expunge.unwrap_or(true);
        let service = self.service.clone();
        blocking(service, move |service| {
            service
                .delete(&args.account, &args.folder, args.uid, expunge)
                .map_err(|err| format!("{err:#}"))
        })
        .await?;
        Ok(json!({ "ok": true, "uid": args.uid, "expunged": expunge }).to_string())
    }

    #[tool(description = "把邮件附件保存到本地目录，返回保存后的路径")]
    async fn save_attachment(
        &self,
        Parameters(args): Parameters<SaveAttachmentArgs>,
    ) -> Result<String, String> {
        let service = self.service.clone();
        let directory = args.directory.clone();
        let saved = blocking(service, move |service| {
            let folder_prefix = format!("{}/", args.folder.trim_end_matches('/'));
            let _ = folder_prefix;
            let name = service
                .fetch_message(&args.account, &args.folder, args.uid)
                .map_err(|err| format!("{err:#}"))?
                .parsed
                .attachments
                .get(args.index)
                .map(|attachment| attachment.name.clone())
                .ok_or_else(|| format!("第 {} 个附件不存在", args.index + 1))?;
            let mut path = PathBuf::from(&directory);
            std::fs::create_dir_all(&path).map_err(|err| format!("创建目录失败：{err}"))?;
            path.push(name);
            service
                .save_attachment(&args.account, &args.folder, args.uid, args.index, &path)
                .map_err(|err| format!("{err:#}"))
        })
        .await?;
        Ok(json!({ "ok": true, "path": saved.display().to_string() }).to_string())
    }

    #[tool(description = "检查账户的 IMAP/SMTP 连接是否可用")]
    async fn account_status(
        &self,
        Parameters(args): Parameters<AccountArgs>,
    ) -> Result<String, String> {
        let service = self.service.clone();
        let account_name = args.account.clone();
        let status = blocking(service, move |service| {
            service
                .test_connection(&account_name)
                .map_err(|err| format!("{err:#}"))
        })
        .await?;
        Ok(json!({ "account": args.account, "ok": true, "detail": status }).to_string())
    }
}

fn tls_label(tls: crate::config::TlsMode) -> &'static str {
    match tls {
        crate::config::TlsMode::Implicit => "implicit",
        crate::config::TlsMode::Starttls => "starttls",
        crate::config::TlsMode::None => "none",
    }
}

fn header_json(message: &crate::model::MessageHeader) -> serde_json::Value {
    json!({
        "uid": message.uid,
        "subject": message.subject,
        "from": message.from.iter().map(|a| a.display()).collect::<Vec<_>>(),
        "to": message.to.iter().map(|a| a.display()).collect::<Vec<_>>(),
        "date": message.date,
        "unread": !message.is_seen(),
        "size": message.size,
        "message_id": message.message_id,
    })
}

/// 在独立 tokio 运行时里跑 stdio MCP 服务器（阻塞直到客户端断开）。
pub fn run(service: MailService, read_only: bool) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let handler = MailMcp {
            service: Arc::new(service),
            read_only,
        };
        let running = handler.serve(rmcp::transport::io::stdio()).await?;
        running.waiting().await?;
        Ok::<(), anyhow::Error>(())
    })
}
