//! 演示用 SMTP 服务器：接收邮件并存入「已发送」，供客户端端到端验证发信链路。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::demo::store::Store;

const CAPABILITIES: &str =
    "250-rustmail.demo\r\n250-SIZE 10485760\r\n250-AUTH PLAIN LOGIN\r\n250 HELP\r\n";
const B64_USERNAME_PROMPT: &str = "VXNlcm5hbWU6"; // "Username:"
const B64_PASSWORD_PROMPT: &str = "UGFzc3dvcmQ6"; // "Password:"

pub fn handle_connection(stream: TcpStream, store: Arc<Mutex<Store>>) {
    // 监听套接字是非阻塞的，Windows 上 accept 出来的连接会继承该标志。
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(300)));
    let mut session = Session { stream, store };
    session.run();
}

struct Session {
    stream: TcpStream,
    store: Arc<Mutex<Store>>,
}

impl Session {
    fn run(&mut self) {
        if self
            .write_line("220 rustmail.demo ESMTP 演示服务就绪")
            .is_err()
        {
            return;
        }
        loop {
            let line = match self.read_line() {
                Ok(Some(line)) => line,
                _ => return,
            };
            let upper = line.trim().to_ascii_uppercase();
            let outcome = if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                self.stream
                    .write_all(CAPABILITIES.as_bytes())
                    .and_then(|_| self.stream.flush())
            } else if upper.starts_with("AUTH PLAIN") {
                self.write_line("235 2.7.0 认证成功")
            } else if upper.starts_with("AUTH LOGIN") {
                self.auth_login()
            } else if upper.starts_with("MAIL FROM") {
                self.write_line("250 2.1.0 发件人已接受")
            } else if upper.starts_with("RCPT TO") {
                self.write_line("250 2.1.5 收件人已接受")
            } else if upper.trim() == "DATA" {
                self.receive_data()
            } else if upper.trim() == "RSET" {
                self.write_line("250 2.0.0 已重置")
            } else if upper.trim() == "NOOP" {
                self.write_line("250 2.0.0 OK")
            } else if upper.trim() == "QUIT" {
                let _ = self.write_line("221 2.0.0 再见");
                return;
            } else {
                self.write_line("502 5.5.2 演示服务器未实现该命令")
            };
            if outcome.is_err() {
                return;
            }
        }
    }

    fn auth_login(&mut self) -> std::io::Result<()> {
        self.write_line(&format!("334 {B64_USERNAME_PROMPT}"))?;
        let _ = self.read_line()?;
        self.write_line(&format!("334 {B64_PASSWORD_PROMPT}"))?;
        let _ = self.read_line()?;
        self.write_line("235 2.7.0 认证成功")
    }

    fn receive_data(&mut self) -> std::io::Result<()> {
        self.write_line("354 请以 <CRLF>.<CRLF> 结束数据")?;
        let mut raw: Vec<u8> = Vec::new();
        loop {
            let Some(line) = self.read_line()? else {
                return Ok(());
            };
            if line == "." {
                break;
            }
            let line = line
                .strip_prefix("..")
                .map(|rest| format!(".{rest}"))
                .unwrap_or(line);
            raw.extend_from_slice(line.as_bytes());
            raw.extend_from_slice(b"\r\n");
        }
        let store = self.store.clone();
        let mut store = store.lock().unwrap();
        store.append("Sent", raw, &["\\Seen".to_string()], None);
        drop(store);
        self.write_line("250 2.0.0 已接收，邮件已存入「已发送」")
    }

    fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        self.stream.write_all(line.as_bytes())?;
        self.stream.write_all(b"\r\n")?;
        self.stream.flush()
    }

    fn read_line(&mut self) -> std::io::Result<Option<String>> {
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match self.stream.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    buf.push(byte[0]);
                    if buf.ends_with(b"\r\n") {
                        break;
                    }
                    if buf.len() > 1024 * 1024 {
                        return Err(std::io::Error::other("SMTP 命令行过长"));
                    }
                }
                Err(err) => return Err(err),
            }
        }
        Ok(Some(
            String::from_utf8_lossy(&buf)
                .trim_end_matches(['\r', '\n'])
                .to_string(),
        ))
    }
}
