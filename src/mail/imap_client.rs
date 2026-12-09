//! IMAP 收信客户端：统一明文/TLS/STARTTLS，封装文件夹、列表、正文、Flags、删除与 APPEND。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use imap::types::{Flag, NameAttribute};
use imap::Session;

use crate::config::{Account, ServerConfig, TlsMode};
use crate::mail::parse;
use crate::model::{Folder, MessageHeader};

/// 统一的 IMAP 数据流：明文或 TLS。
pub enum ImapStream {
    Plain(TcpStream),
    Tls(Box<native_tls::TlsStream<TcpStream>>),
}

impl Read for ImapStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            ImapStream::Plain(stream) => stream.read(buf),
            ImapStream::Tls(stream) => stream.read(buf),
        }
    }
}

impl Write for ImapStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            ImapStream::Plain(stream) => stream.write(buf),
            ImapStream::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            ImapStream::Plain(stream) => stream.flush(),
            ImapStream::Tls(stream) => stream.flush(),
        }
    }
}

fn tls_connector(cfg: &ServerConfig) -> Result<native_tls::TlsConnector> {
    native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(cfg.insecure)
        .danger_accept_invalid_hostnames(cfg.insecure)
        .build()
        .context("初始化 TLS 失败")
}

fn connect_tcp(host: &str, port: u16) -> Result<TcpStream> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("解析服务器地址失败：{host}:{port}"))?
        .collect();
    let mut last_error = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(15)) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_error = Some(err),
        }
    }
    Err(anyhow!(
        "连接 {host}:{port} 失败：{}",
        last_error
            .map(|e| e.to_string())
            .unwrap_or_else(|| "没有可用地址".to_string())
    ))
}

/// 逐字节读取一行服务器应答（仅用于 STARTTLS 握手阶段）。
fn read_status_line(stream: &mut impl Read) -> Result<String> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte)?;
        if n == 0 {
            bail!("连接被服务器关闭");
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n") {
            break;
        }
        if buf.len() > 16 * 1024 {
            bail!("服务器响应过长");
        }
    }
    Ok(String::from_utf8_lossy(&buf)
        .trim_end_matches(['\r', '\n'])
        .to_string())
}

fn name_attribute_label(attr: &NameAttribute<'_>) -> String {
    match attr {
        NameAttribute::NoInferiors => "\\Noinferiors".to_string(),
        NameAttribute::NoSelect => "\\Noselect".to_string(),
        NameAttribute::Marked => "\\Marked".to_string(),
        NameAttribute::Unmarked => "\\Unmarked".to_string(),
        NameAttribute::Custom(name) => name.to_string(),
    }
}

fn friendly_imap_error(context: &str, err: imap::Error) -> anyhow::Error {
    let detail = match &err {
        imap::Error::No(msg) => format!("服务器拒绝（NO）：{msg}"),
        imap::Error::Bad(msg) => format!("命令格式错误（BAD）：{msg}"),
        imap::Error::ConnectionLost => "连接已断开".to_string(),
        imap::Error::Io(io) => format!("网络错误：{io}"),
        imap::Error::Tls(tls) => format!("TLS 错误：{tls}"),
        imap::Error::TlsHandshake(_) => "TLS 握手失败".to_string(),
        imap::Error::Parse(_) => "无法解析服务器响应".to_string(),
        imap::Error::Validate(_) => "命令参数不合法".to_string(),
        imap::Error::Append => "APPEND 被服务器拒绝".to_string(),
        other => other.to_string(),
    };
    anyhow!("{context}（{detail}）")
}

fn describe_handshake(err: native_tls::HandshakeError<TcpStream>) -> String {
    match err {
        native_tls::HandshakeError::Failure(failure) => {
            format!("证书校验或 TLS 协商失败（{failure}）")
        }
        native_tls::HandshakeError::WouldBlock(_) => "TLS 握手未完成".to_string(),
    }
}

const HEADER_ITEMS: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER])";

/// 一个已登录的 IMAP 会话。
pub struct ImapConnection {
    session: Session<ImapStream>,
    pub account: String,
    pub mailbox: Option<String>,
}

impl ImapConnection {
    /// 建连、握手、登录。
    pub fn connect(account: &Account, password: &str) -> Result<Self> {
        let cfg = &account.imap;
        let username = cfg.effective_username(&account.email);
        let mut tcp = connect_tcp(&cfg.host, cfg.port)?;
        tcp.set_read_timeout(Some(Duration::from_secs(30)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(30)))?;

        let client = match cfg.tls {
            TlsMode::Implicit => {
                let connector = tls_connector(cfg)?;
                let stream = connector
                    .connect(&cfg.host, tcp)
                    .map_err(|e| anyhow!("TLS 握手失败：{}", describe_handshake(e)))?;
                let mut client = imap::Client::new(ImapStream::Tls(Box::new(stream)));
                client
                    .read_greeting()
                    .map_err(|e| friendly_imap_error("读取 IMAP 欢迎语失败", e))?;
                client
            }
            TlsMode::None => {
                let mut client = imap::Client::new(ImapStream::Plain(tcp));
                client
                    .read_greeting()
                    .map_err(|e| friendly_imap_error("读取 IMAP 欢迎语失败", e))?;
                client
            }
            TlsMode::Starttls => {
                let greeting = read_status_line(&mut tcp)?;
                let upper = greeting.to_ascii_uppercase();
                if !upper.starts_with("* OK") && !upper.starts_with("* PREAUTH") {
                    bail!("IMAP 服务器欢迎语异常：{greeting}");
                }
                tcp.write_all(b"rustmail0 STARTTLS\r\n")?;
                tcp.flush()?;
                loop {
                    let line = read_status_line(&mut tcp)?;
                    let line_upper = line.to_ascii_uppercase();
                    if line_upper.starts_with("RUSTMAIL0 ") {
                        if !line_upper.contains(" OK") {
                            bail!("服务器拒绝 STARTTLS：{line}");
                        }
                        break;
                    }
                    if line_upper.starts_with('*') && line_upper.contains("BYE") {
                        bail!("服务器在 STARTTLS 阶段断开：{line}");
                    }
                }
                let connector = tls_connector(cfg)?;
                let stream = connector
                    .connect(&cfg.host, tcp)
                    .map_err(|e| anyhow!("STARTTLS 握手失败：{}", describe_handshake(e)))?;
                // 欢迎语已在明文阶段消费，这里只包一层客户端。
                imap::Client::new(ImapStream::Tls(Box::new(stream)))
            }
        };

        let session = client
            .login(&username, password)
            .map_err(|(err, _client)| match err {
                imap::Error::No(_) | imap::Error::Bad(_) => {
                    anyhow!("IMAP 登录被拒绝，请检查账号、密码或客户端授权码（服务器提示：{err}）")
                }
                other => friendly_imap_error("IMAP 登录失败", other),
            })?;

        Ok(Self {
            session,
            account: account.name.clone(),
            mailbox: None,
        })
    }

    /// 列出所有文件夹（跳过 \Noselect 的容器）。
    pub fn list_folders(&mut self) -> Result<Vec<Folder>> {
        let names = self
            .session
            .list(Some(""), Some("*"))
            .map_err(|e| friendly_imap_error("列出文件夹失败", e))?;
        let mut folders = Vec::new();
        for name in names.iter() {
            let attributes: Vec<String> =
                name.attributes().iter().map(name_attribute_label).collect();
            let folder = Folder {
                name: name.name().to_string(),
                delimiter: name.delimiter().and_then(|d| d.chars().next()),
                attributes,
                unread: None,
                total: None,
            };
            if folder.is_selectable() {
                folders.push(folder);
            }
        }
        Ok(folders)
    }

    /// 未读数与总数（失败时返回 None，不影响列表展示）。
    ///
    /// 说明：`STATUS` 的应答在 `imap` crate 里被当作 unsolicited 事件，
    /// 不会回填 `Mailbox`，所以这里用 SELECT + UID SEARCH UNSEEN 组合取数。
    pub fn folder_counts(&mut self, folder: &str) -> Option<(u32, u32)> {
        let selected = self.session.select(folder).ok()?;
        self.mailbox = Some(folder.to_string());
        let unread = self.session.uid_search("UNSEEN").ok()?.len() as u32;
        Some((unread, selected.exists))
    }

    /// 选中文件夹。
    pub fn select(&mut self, folder: &str) -> Result<()> {
        self.session
            .select(folder)
            .map_err(|e| friendly_imap_error(&format!("选择文件夹 {folder} 失败"), e))?;
        self.mailbox = Some(folder.to_string());
        Ok(())
    }

    /// 拉取某文件夹最近 `limit` 封邮件的头部，返回 (邮件头列表, UIDVALIDITY)。
    ///
    /// `query` 非空时交给服务器做 `SUBJECT` 搜索。
    pub fn fetch_headers(
        &mut self,
        folder: &str,
        limit: usize,
        query: Option<&str>,
    ) -> Result<(Vec<MessageHeader>, u32)> {
        let selected = self
            .session
            .select(folder)
            .map_err(|e| friendly_imap_error(&format!("选择文件夹 {folder} 失败"), e))?;
        self.mailbox = Some(folder.to_string());
        let uid_validity = selected.uid_validity.unwrap_or(0);

        let criteria = match query.map(str::trim) {
            Some(q) if !q.is_empty() => format!("SUBJECT {q}"),
            _ => "ALL".to_string(),
        };
        let mut uids: Vec<u32> = self
            .session
            .uid_search(&criteria)
            .map_err(|e| friendly_imap_error("搜索邮件失败", e))?
            .into_iter()
            .collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        if uids.len() > limit.max(1) {
            uids.truncate(limit.max(1));
        }
        if uids.is_empty() {
            return Ok((Vec::new(), uid_validity));
        }

        let uid_set = uids
            .iter()
            .map(|uid| uid.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let fetches = self
            .session
            .uid_fetch(&uid_set, HEADER_ITEMS)
            .map_err(|e| friendly_imap_error("拉取邮件列表失败", e))?;

        let mut messages = Vec::with_capacity(fetches.len());
        for fetch in fetches.iter() {
            let uid = fetch.uid.unwrap_or(0);
            let flags: Vec<String> = fetch
                .flags()
                .iter()
                .map(|f: &Flag<'_>| f.to_string())
                .collect();
            let info = match fetch.header() {
                Some(header) => parse::parse_headers(header),
                None => Default::default(),
            };
            messages.push(MessageHeader {
                uid,
                seq: fetch.message,
                subject: info.subject,
                from: info.from,
                to: info.to,
                cc: info.cc,
                date: fetch.internal_date().map(|d| d.to_rfc3339()).or(info.date),
                size: fetch.size,
                flags,
                message_id: info.message_id,
            });
        }
        messages.sort_by_key(|message| std::cmp::Reverse(message.sort_key()));
        Ok((messages, uid_validity))
    }

    /// 未读总数。
    pub fn unread_count(&mut self, folder: &str) -> Result<u32> {
        self.select(folder)?;
        let uids = self
            .session
            .uid_search("UNSEEN")
            .map_err(|e| friendly_imap_error("统计未读邮件失败", e))?;
        Ok(uids.len() as u32)
    }

    /// 拉取完整原始邮件（`BODY.PEEK[]`）。
    pub fn fetch_raw(&mut self, uid: u32) -> Result<Vec<u8>> {
        let fetches = self
            .session
            .uid_fetch(uid.to_string(), "(UID BODY.PEEK[])")
            .map_err(|e| friendly_imap_error("拉取邮件正文失败", e))?;
        let fetch = fetches
            .iter()
            .next()
            .ok_or_else(|| anyhow!("服务器没有返回 UID {uid} 的邮件"))?;
        fetch
            .body()
            .map(|body| body.to_vec())
            .ok_or_else(|| anyhow!("UID {uid} 的邮件没有正文"))
    }

    /// 设置/清除 `\Seen`。
    pub fn set_seen(&mut self, uid: u32, seen: bool) -> Result<()> {
        let op = if seen { "+FLAGS" } else { "-FLAGS" };
        let query = format!("{op} (\\Seen)");
        self.session
            .uid_store(uid.to_string(), query.as_str())
            .map_err(|e| friendly_imap_error("更新已读状态失败", e))?;
        Ok(())
    }

    /// 删除邮件：先打 `\Deleted`，可选立即 EXPUNGE。
    pub fn delete(&mut self, uid: u32, expunge: bool) -> Result<()> {
        self.session
            .uid_store(uid.to_string(), "+FLAGS (\\Deleted)")
            .map_err(|e| friendly_imap_error("删除邮件失败", e))?;
        if expunge {
            self.session
                .uid_expunge(uid.to_string())
                .map_err(|e| friendly_imap_error("彻底删除邮件失败", e))?;
        }
        Ok(())
    }

    /// 追加邮件（用于保存到「已发送」/草稿）。
    pub fn append(&mut self, folder: &str, raw: &[u8]) -> Result<()> {
        self.session
            .append(folder, raw)
            .map_err(|e| friendly_imap_error(&format!("追加邮件到 {folder} 失败"), e))
    }

    /// 保活探测。
    pub fn noop(&mut self) -> Result<()> {
        self.session
            .noop()
            .map_err(|e| friendly_imap_error("连接保活失败", e))
    }

    /// 主动登出（忽略错误，用于清理）。
    pub fn logout(&mut self) {
        let _ = self.session.logout();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_connector_honours_settings() {
        let cfg = ServerConfig {
            insecure: true,
            ..ServerConfig::default()
        };
        assert!(tls_connector(&cfg).is_ok());
    }

    #[test]
    fn connect_reports_unreachable_host() {
        let account = Account {
            name: "t".into(),
            email: "t@example.com".into(),
            display_name: String::new(),
            sent_folder: "Sent".into(),
            refresh_secs: 60,
            imap: ServerConfig {
                host: "127.0.0.1".into(),
                port: 1,
                tls: TlsMode::None,
                username: "t".into(),
                insecure: false,
            },
            smtp: ServerConfig::default(),
        };
        let result = ImapConnection::connect(&account, "x");
        assert!(result.is_err());
        if let Err(err) = result {
            assert!(err.to_string().contains("连接") || err.to_string().contains("失败"));
        }
    }

    #[test]
    fn name_attributes_map_to_protocol_text() {
        assert_eq!(name_attribute_label(&NameAttribute::NoSelect), "\\Noselect");
        assert_eq!(
            name_attribute_label(&NameAttribute::Custom("\\Junk".into())),
            "\\Junk"
        );
    }
}
