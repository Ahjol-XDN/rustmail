//! 自实现的 SMTP 发信客户端（本地缓存中没有 `lettre`）。
//!
//! 支持：隐式 TLS（465）、STARTTLS（587）、明文（演示服务器）；认证支持 `AUTH PLAIN` 与 `AUTH LOGIN`。

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;

use crate::config::{ServerConfig, TlsMode};

/// 统一的 SMTP 数据流。
pub enum SmtpStream {
    Plain(TcpStream),
    Tls(Box<native_tls::TlsStream<TcpStream>>),
    /// 仅供 STARTTLS 升级过程中临时占位。
    Closed,
}

impl Read for SmtpStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            SmtpStream::Plain(stream) => stream.read(buf),
            SmtpStream::Tls(stream) => stream.read(buf),
            SmtpStream::Closed => Err(std::io::Error::other("SMTP 连接已关闭")),
        }
    }
}

impl Write for SmtpStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            SmtpStream::Plain(stream) => stream.write(buf),
            SmtpStream::Tls(stream) => stream.write(buf),
            SmtpStream::Closed => Err(std::io::Error::other("SMTP 连接已关闭")),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            SmtpStream::Plain(stream) => stream.flush(),
            SmtpStream::Tls(stream) => stream.flush(),
            SmtpStream::Closed => Ok(()),
        }
    }
}

/// 一行（或一组多行）服务器应答。
#[derive(Debug, Clone, Default)]
pub struct Response {
    pub code: u16,
    pub lines: Vec<String>,
}

impl Response {
    pub fn text(&self) -> String {
        self.lines.join(" ")
    }

    pub fn is_ok(&self) -> bool {
        (200..400).contains(&self.code)
    }

    fn capabilities_text(&self) -> String {
        self.lines.join(" ").to_ascii_uppercase()
    }
}

fn connect_tcp(host: &str, port: u16) -> Result<TcpStream> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("解析 SMTP 服务器地址失败：{host}:{port}"))?
        .collect();
    let mut last_error = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(15)) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_error = Some(err),
        }
    }
    Err(anyhow!(
        "连接 SMTP 服务器 {host}:{port} 失败：{}",
        last_error
            .map(|e| e.to_string())
            .unwrap_or_else(|| "没有可用地址".to_string())
    ))
}

fn tls_connector(cfg: &ServerConfig) -> Result<native_tls::TlsConnector> {
    native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(cfg.insecure)
        .danger_accept_invalid_hostnames(cfg.insecure)
        .build()
        .context("初始化 SMTP TLS 失败")
}

/// SMTP 报文打点转义：以 `.` 开头的行前面补一个 `.`，并统一 CRLF 行尾。
pub fn dot_stuff(raw: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw);
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 20 + 8);
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with('.') {
            out.push(b'.');
        }
        out.extend_from_slice(line.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

/// 一个 SMTP 连接。
pub struct SmtpClient {
    stream: SmtpStream,
    pub host: String,
}

impl SmtpClient {
    /// 建立连接并完成 EHLO/STARTTLS/认证。
    pub fn connect(cfg: &ServerConfig, username: &str, password: &str) -> Result<Self> {
        let tcp = connect_tcp(&cfg.host, cfg.port)?;
        tcp.set_read_timeout(Some(Duration::from_secs(30)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(30)))?;

        let stream = match cfg.tls {
            TlsMode::Implicit => {
                let connector = tls_connector(cfg)?;
                let stream = connector
                    .connect(&cfg.host, tcp)
                    .map_err(|e| anyhow!("SMTP TLS 握手失败：{e}"))?;
                SmtpStream::Tls(Box::new(stream))
            }
            TlsMode::None | TlsMode::Starttls => SmtpStream::Plain(tcp),
        };

        let mut client = Self {
            stream,
            host: cfg.host.clone(),
        };
        let greeting = client.read_response()?;
        if greeting.code != 220 {
            bail!(
                "SMTP 服务器拒绝了连接：{} {}",
                greeting.code,
                greeting.text()
            );
        }

        let caps = client.ehlo()?;
        if cfg.tls == TlsMode::Starttls {
            if !caps.capabilities_text().contains("STARTTLS") {
                bail!("SMTP 服务器未提供 STARTTLS，无法加密传输");
            }
            client.send_line("STARTTLS")?;
            let resp = client.read_response()?;
            if resp.code != 220 {
                bail!("SMTP 服务器拒绝 STARTTLS：{} {}", resp.code, resp.text());
            }
            let plain = std::mem::replace(&mut client.stream, SmtpStream::Closed);
            let SmtpStream::Plain(tcp) = plain else {
                bail!("SMTP STARTTLS 状态异常");
            };
            let connector = tls_connector(cfg)?;
            let stream = connector
                .connect(&cfg.host, tcp)
                .map_err(|e| anyhow!("SMTP STARTTLS 握手失败：{e}"))?;
            client.stream = SmtpStream::Tls(Box::new(stream));
            client.ehlo()?;
        }

        if !username.trim().is_empty() && !password.is_empty() {
            client.authenticate(username, password)?;
        }
        Ok(client)
    }

    fn ehlo(&mut self) -> Result<Response> {
        self.send_line("EHLO rustmail.local")?;
        let resp = self.read_response()?;
        if resp.code != 250 {
            bail!("SMTP EHLO 失败：{} {}", resp.code, resp.text());
        }
        Ok(resp)
    }

    fn authenticate(&mut self, username: &str, password: &str) -> Result<()> {
        let token =
            base64::engine::general_purpose::STANDARD.encode(format!("\0{username}\0{password}"));
        self.send_line(&format!("AUTH PLAIN {token}"))?;
        let resp = self.read_response()?;
        match resp.code {
            235 => return Ok(()),
            503 => return Ok(()),
            _ => {}
        }
        // 回退到 AUTH LOGIN
        self.send_line("AUTH LOGIN")?;
        let resp = self.read_response()?;
        if resp.code != 334 {
            bail!(
                "SMTP 认证失败（AUTH PLAIN/LOGIN 均被拒绝）：{} {}",
                resp.code,
                resp.text()
            );
        }
        self.send_line(&base64::engine::general_purpose::STANDARD.encode(username))?;
        let resp = self.read_response()?;
        if resp.code != 334 {
            bail!("SMTP 认证失败：{} {}", resp.code, resp.text());
        }
        self.send_line(&base64::engine::general_purpose::STANDARD.encode(password))?;
        let resp = self.read_response()?;
        if resp.code == 235 {
            Ok(())
        } else {
            Err(anyhow!(
                "SMTP 认证失败，请检查用户名/密码/授权码：{} {}",
                resp.code,
                resp.text()
            ))
        }
    }

    /// 发一封已经构建好的 RFC 5322 报文。
    pub fn send(&mut self, from: &str, recipients: &[String], raw: &[u8]) -> Result<()> {
        if recipients.is_empty() {
            bail!("没有收件人");
        }
        self.send_line(&format!("MAIL FROM:<{from}>"))?;
        let resp = self.read_response()?;
        if resp.code != 250 {
            bail!("MAIL FROM 被拒绝：{} {}", resp.code, resp.text());
        }
        for recipient in recipients {
            self.send_line(&format!("RCPT TO:<{recipient}>"))?;
            let resp = self.read_response()?;
            if resp.code != 250 && resp.code != 251 {
                bail!("收件人 {recipient} 被拒绝：{} {}", resp.code, resp.text());
            }
        }
        self.send_line("DATA")?;
        let resp = self.read_response()?;
        if resp.code != 354 {
            bail!("DATA 被拒绝：{} {}", resp.code, resp.text());
        }
        let payload = dot_stuff(raw);
        self.stream
            .write_all(&payload)
            .context("写入邮件正文失败")?;
        self.stream.flush()?;
        let resp = self.read_response()?;
        if resp.code != 250 {
            bail!("邮件未被接收：{} {}", resp.code, resp.text());
        }
        Ok(())
    }

    /// 探活：连接 + EHLO（+ 认证）后立即退出。
    pub fn probe(cfg: &ServerConfig, username: &str, password: &str) -> Result<()> {
        let mut client = Self::connect(cfg, username, password)?;
        client.quit();
        Ok(())
    }

    /// 发送 QUIT 并尽力关闭连接。
    pub fn quit(&mut self) {
        let _ = self.send_line("QUIT");
        let _ = self.read_response();
    }

    fn send_line(&mut self, line: &str) -> Result<()> {
        let mut payload = line.as_bytes().to_vec();
        payload.extend_from_slice(b"\r\n");
        self.stream
            .write_all(&payload)
            .context("写入 SMTP 命令失败")?;
        self.stream.flush().context("刷新 SMTP 连接失败")
    }

    fn read_line(&mut self) -> Result<String> {
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            let n = self.stream.read(&mut byte).context("读取 SMTP 应答失败")?;
            if n == 0 {
                bail!("SMTP 服务器关闭了连接");
            }
            buf.push(byte[0]);
            if buf.ends_with(b"\r\n") {
                break;
            }
            if buf.len() > 64 * 1024 {
                bail!("SMTP 应答过长");
            }
        }
        Ok(String::from_utf8_lossy(&buf)
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }

    /// 读取一条应答；`250-...` 形式的多行应答会一次性读完。
    pub fn read_response(&mut self) -> Result<Response> {
        let mut response = Response::default();
        loop {
            let line = self.read_line()?;
            if line.len() < 3 {
                bail!("SMTP 应答格式异常：{line}");
            }
            let code: u16 = line[..3]
                .parse()
                .map_err(|_| anyhow!("SMTP 应答状态码异常：{line}"))?;
            response.code = code;
            let rest = line[3..].trim_start();
            let continued = line.as_bytes().get(3) == Some(&b'-');
            response.lines.push(rest.to_string());
            if !continued {
                break;
            }
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_stuffing_protects_lines() {
        let payload = dot_stuff(b"line1\r\n.hidden\r\n..double\r\n");
        let text = String::from_utf8(payload).unwrap();
        assert!(text.starts_with("line1\r\n..hidden\r\n...double\r\n"));
        assert!(text.ends_with(".\r\n"));
    }

    #[test]
    fn starttls_requires_capability() {
        let cfg = ServerConfig {
            host: "127.0.0.1".into(),
            port: 1,
            tls: TlsMode::Starttls,
            username: String::new(),
            insecure: false,
        };
        assert!(SmtpClient::connect(&cfg, "", "").is_err());
    }
}
