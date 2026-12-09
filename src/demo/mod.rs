//! 内置演示环境：在 127.0.0.1 上启动明文 mock IMAP + SMTP 服务器，并合成一个演示账户。
//!
//! 用途：GUI/CLI/MCP 的 `--demo`、以及集成测试。真实邮箱不可用时也能验证完整收信/发信链路。

pub mod imap;
pub mod seed;
pub mod smtp;
pub mod store;

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result};

use crate::config::{Account, ServerConfig, TlsMode};
use crate::demo::store::Store;

/// DEMO 账户名。
pub const DEMO_ACCOUNT: &str = "demo";

/// 演示服务器句柄：Drop 时停止接受新连接。
pub struct DemoServer {
    pub imap_port: u16,
    pub smtp_port: u16,
    store: Arc<Mutex<Store>>,
    stop: Arc<AtomicBool>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl DemoServer {
    /// 用随机端口启动。
    pub fn start() -> Result<Self> {
        Self::start_on(0, 0)
    }

    /// 指定端口启动（0 表示随机端口）。
    pub fn start_on(imap_port: u16, smtp_port: u16) -> Result<Self> {
        let imap_listener = TcpListener::bind(("127.0.0.1", imap_port))
            .with_context(|| format!("绑定演示 IMAP 端口失败：{imap_port}"))?;
        let smtp_listener = TcpListener::bind(("127.0.0.1", smtp_port))
            .with_context(|| format!("绑定演示 SMTP 端口失败：{smtp_port}"))?;
        imap_listener
            .set_nonblocking(true)
            .context("设置 IMAP 监听为非阻塞失败")?;
        smtp_listener
            .set_nonblocking(true)
            .context("设置 SMTP 监听为非阻塞失败")?;

        let actual_imap_port = imap_listener.local_addr()?.port();
        let actual_smtp_port = smtp_listener.local_addr()?.port();

        let store = Arc::new(Mutex::new(seed::seeded_store()));
        let stop = Arc::new(AtomicBool::new(false));

        let threads = vec![
            spawn_accept_loop(imap_listener, store.clone(), stop.clone(), ConnKind::Imap),
            spawn_accept_loop(smtp_listener, store.clone(), stop.clone(), ConnKind::Smtp),
        ];

        Ok(Self {
            imap_port: actual_imap_port,
            smtp_port: actual_smtp_port,
            store,
            stop,
            threads: Mutex::new(threads),
        })
    }

    /// 共享的内存邮箱（测试里用来断言发信结果）。
    pub fn store(&self) -> Arc<Mutex<Store>> {
        self.store.clone()
    }

    /// 与演示服务器对应的账户配置（明文、免认证）。
    pub fn account(&self) -> Account {
        demo_account(self.imap_port, self.smtp_port)
    }

    /// 停止接受新连接（已建立的连接由各自的处理线程负责）。
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for DemoServer {
    fn drop(&mut self) {
        self.shutdown();
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for handle in threads {
            let _ = handle.join();
        }
    }
}

enum ConnKind {
    Imap,
    Smtp,
}

fn spawn_accept_loop(
    listener: TcpListener,
    store: Arc<Mutex<Store>>,
    stop: Arc<AtomicBool>,
    kind: ConnKind,
) -> JoinHandle<()> {
    thread::spawn(move || loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let store = store.clone();
                match kind {
                    ConnKind::Imap => {
                        thread::spawn(move || imap::handle_connection(stream, store));
                    }
                    ConnKind::Smtp => {
                        thread::spawn(move || smtp::handle_connection(stream, store));
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break,
        }
    })
}

/// 构造一个指向演示服务器的账户（明文 + 无认证）。
pub fn demo_account(imap_port: u16, smtp_port: u16) -> Account {
    Account {
        name: DEMO_ACCOUNT.to_string(),
        email: "demo@rustmail.local".to_string(),
        display_name: "演示用户".to_string(),
        sent_folder: "Sent".to_string(),
        refresh_secs: 30,
        imap: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: imap_port,
            tls: TlsMode::None,
            username: "demo".to_string(),
            insecure: false,
        },
        smtp: ServerConfig {
            host: "127.0.0.1".to_string(),
            port: smtp_port,
            tls: TlsMode::None,
            username: "demo".to_string(),
            insecure: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;

    #[test]
    fn server_accepts_connections_on_both_ports() {
        let server = DemoServer::start().unwrap();
        let imap = TcpStream::connect(("127.0.0.1", server.imap_port)).unwrap();
        let mut reader = BufReader::new(imap);
        let mut greeting = String::new();
        reader.read_line(&mut greeting).unwrap();
        assert!(greeting.starts_with("* OK"), "greeting was {greeting:?}");

        let mut smtp = TcpStream::connect(("127.0.0.1", server.smtp_port)).unwrap();
        let mut smtp_reader = BufReader::new(smtp.try_clone().unwrap());
        let mut greeting = String::new();
        smtp_reader.read_line(&mut greeting).unwrap();
        assert!(greeting.starts_with("220"), "greeting was {greeting:?}");
        smtp.write_all(b"EHLO test\r\n").unwrap();
        let mut response = String::new();
        smtp_reader.read_line(&mut response).unwrap();
        assert!(response.starts_with("250"), "response was {response:?}");
    }

    #[test]
    fn demo_account_points_at_local_server() {
        let server = DemoServer::start().unwrap();
        let account = server.account();
        assert_eq!(account.name, DEMO_ACCOUNT);
        assert_eq!(account.imap.tls, TlsMode::None);
        assert_eq!(account.imap.port, server.imap_port);
        assert_eq!(account.smtp.port, server.smtp_port);
    }

    #[test]
    fn store_is_seeded() {
        let server = DemoServer::start().unwrap();
        let store = server.store();
        let store = store.lock().unwrap();
        assert!(store.messages("INBOX").len() >= 12);
    }
}
