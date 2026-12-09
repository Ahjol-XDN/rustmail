//! GUI 后台工作线程：每个账户一个线程，持有 IMAP 连接，通过 mpsc 与界面通信。
//!
//! 界面线程永不做阻塞 IO；线程完成操作后用 `egui::Context::request_repaint` 唤醒界面。

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use crate::config::Account;
use crate::mail::imap_client::ImapConnection;
use crate::mail::parse;
use crate::mail::parse::ParsedMessage;
use crate::mail::smtp::SmtpClient;
use crate::mime::{build_message, BuildParams};
use crate::model::{ComposeMessage, Folder, MessageHeader, OutgoingAttachment};
use crate::store::{CacheStore, CachedFolder};

/// 界面发给工作线程的任务。
pub enum Job {
    RefreshFolders,
    SelectFolder {
        folder: String,
        limit: usize,
        query: Option<String>,
    },
    LoadBody {
        uid: u32,
    },
    SetSeen {
        uid: u32,
        seen: bool,
    },
    Delete {
        uid: u32,
    },
    SaveAttachment {
        uid: u32,
        index: usize,
        path: String,
    },
    Send {
        compose: ComposeMessage,
    },
    Shutdown,
}

/// 工作线程回报给界面的事件。
#[derive(Debug, Clone)]
pub enum Event {
    Connected,
    Folders(Vec<Folder>),
    Messages {
        folder: String,
        messages: Vec<MessageHeader>,
        uid_validity: u32,
        from_cache: bool,
    },
    Body {
        uid: u32,
        message: Box<ParsedMessage>,
        raw_len: usize,
    },
    Flags {
        uid: u32,
        seen: bool,
    },
    Deleted {
        uid: u32,
    },
    Sent {
        summary: String,
    },
    Busy(bool),
    Status(String),
    Error {
        context: String,
        message: String,
    },
}

/// 一个账户的工作线程句柄。
pub struct AccountWorker {
    pub account: Account,
    job_tx: Sender<Job>,
    pub event_rx: Receiver<Event>,
    handle: Option<JoinHandle<()>>,
}

impl AccountWorker {
    pub fn spawn(
        account: Account,
        password: String,
        cache_root: PathBuf,
        ctx: egui::Context,
    ) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<Job>();
        let (event_tx, event_rx) = mpsc::channel::<Event>();
        let worker_account = account.clone();
        let handle = thread::spawn(move || {
            run_worker(worker_account, password, cache_root, job_rx, event_tx, ctx)
        });
        Self {
            account,
            job_tx,
            event_rx,
            handle: Some(handle),
        }
    }

    pub fn send(&self, job: Job) {
        let _ = self.job_tx.send(job);
    }
}

impl Drop for AccountWorker {
    fn drop(&mut self) {
        let _ = self.job_tx.send(Job::Shutdown);
        // 不 join：避免退出时被一次网络读超时卡住；线程随进程结束。
        self.handle.take();
    }
}

fn run_worker(
    account: Account,
    password: String,
    cache_root: PathBuf,
    job_rx: Receiver<Job>,
    event_tx: Sender<Event>,
    ctx: egui::Context,
) {
    let cache = CacheStore::new(cache_root);
    let mut connection: Option<ImapConnection> = None;
    let mut folder = String::from("INBOX");

    let notify = |event: Event| {
        let _ = event_tx.send(event);
        ctx.request_repaint();
    };

    for job in job_rx {
        match job {
            Job::Shutdown => break,
            Job::RefreshFolders => {
                notify(Event::Busy(true));
                match ensure_connection(&account, &password, &mut connection) {
                    Ok(()) => match connection.as_mut().unwrap().list_folders() {
                        Ok(mut folders) => {
                            for item in folders.iter_mut() {
                                if let Some((unread, total)) =
                                    connection.as_mut().unwrap().folder_counts(&item.name)
                                {
                                    item.unread = Some(unread);
                                    item.total = Some(total);
                                }
                            }
                            let _ = cache.save_folders(&account.name, &folders);
                            notify(Event::Folders(folders));
                            notify(Event::Status("文件夹已刷新".to_string()));
                        }
                        Err(err) => notify(Event::Error {
                            context: "刷新文件夹".to_string(),
                            message: format!("{err:#}"),
                        }),
                    },
                    Err(message) => notify(Event::Error {
                        context: "连接 IMAP".to_string(),
                        message,
                    }),
                }
                notify(Event::Busy(false));
            }
            Job::SelectFolder {
                folder: target,
                limit,
                query,
            } => {
                notify(Event::Busy(true));
                folder = target.clone();
                // 先给出缓存，保证界面立刻有内容（搜索时不使用缓存）
                if query.is_none() {
                    if let Some(cached) = cache.load(&account.name, &target) {
                        notify(Event::Messages {
                            folder: target.clone(),
                            messages: cached.messages,
                            uid_validity: cached.uid_validity,
                            from_cache: true,
                        });
                    }
                }
                match ensure_connection(&account, &password, &mut connection) {
                    Ok(()) => {
                        let result = connection.as_mut().unwrap().fetch_headers(
                            &target,
                            limit,
                            query.as_deref(),
                        );
                        match result {
                            Ok((messages, uid_validity)) => {
                                if query.is_none() {
                                    let _ = cache.save(&CachedFolder {
                                        account: account.name.clone(),
                                        folder: target.clone(),
                                        uid_validity,
                                        fetched_at: crate::mail::now_rfc3339(),
                                        messages: messages.clone(),
                                    });
                                }
                                notify(Event::Messages {
                                    folder: target.clone(),
                                    messages,
                                    uid_validity,
                                    from_cache: false,
                                });
                            }
                            Err(err) => notify(Event::Error {
                                context: format!("加载文件夹 {target}"),
                                message: format!("{err:#}"),
                            }),
                        }
                    }
                    Err(message) => notify(Event::Error {
                        context: "连接 IMAP".to_string(),
                        message,
                    }),
                }
                notify(Event::Busy(false));
            }
            Job::LoadBody { uid } => {
                notify(Event::Busy(true));
                match ensure_connection(&account, &password, &mut connection) {
                    Ok(()) => {
                        let connection = connection.as_mut().unwrap();
                        let result = connection
                            .select(&folder)
                            .and_then(|_| connection.fetch_raw(uid));
                        match result {
                            Ok(raw) => {
                                let raw_len = raw.len();
                                let message = parse::parse_message(&raw);
                                notify(Event::Body {
                                    uid,
                                    message: Box::new(message),
                                    raw_len,
                                });
                            }
                            Err(err) => notify(Event::Error {
                                context: "加载邮件正文".to_string(),
                                message: format!("{err:#}"),
                            }),
                        }
                    }
                    Err(message) => notify(Event::Error {
                        context: "连接 IMAP".to_string(),
                        message,
                    }),
                }
                notify(Event::Busy(false));
            }
            Job::SetSeen { uid, seen } => {
                match ensure_connection(&account, &password, &mut connection) {
                    Ok(()) => {
                        let connection = connection.as_mut().unwrap();
                        let result = connection
                            .select(&folder)
                            .and_then(|_| connection.set_seen(uid, seen));
                        match result {
                            Ok(()) => notify(Event::Flags { uid, seen }),
                            Err(err) => notify(Event::Error {
                                context: "更新已读状态".to_string(),
                                message: format!("{err:#}"),
                            }),
                        }
                    }
                    Err(message) => notify(Event::Error {
                        context: "连接 IMAP".to_string(),
                        message,
                    }),
                }
            }
            Job::Delete { uid } => match ensure_connection(&account, &password, &mut connection) {
                Ok(()) => {
                    let connection = connection.as_mut().unwrap();
                    let result = connection
                        .select(&folder)
                        .and_then(|_| connection.delete(uid, true));
                    match result {
                        Ok(()) => notify(Event::Deleted { uid }),
                        Err(err) => notify(Event::Error {
                            context: "删除邮件".to_string(),
                            message: format!("{err:#}"),
                        }),
                    }
                }
                Err(message) => notify(Event::Error {
                    context: "连接 IMAP".to_string(),
                    message,
                }),
            },
            Job::SaveAttachment { uid, index, path } => {
                match ensure_connection(&account, &password, &mut connection) {
                    Ok(()) => {
                        let connection = connection.as_mut().unwrap();
                        let result = connection
                            .select(&folder)
                            .and_then(|_| connection.fetch_raw(uid));
                        match result {
                            Ok(raw) => match crate::mail::parse::attachment_data(&raw, index) {
                                Some(data) => match std::fs::write(&path, data) {
                                    Ok(()) => notify(Event::Status(format!("附件已保存：{path}"))),
                                    Err(err) => notify(Event::Error {
                                        context: "保存附件".to_string(),
                                        message: format!("写入 {path} 失败：{err}"),
                                    }),
                                },
                                None => notify(Event::Error {
                                    context: "保存附件".to_string(),
                                    message: "这封邮件里没有该附件".to_string(),
                                }),
                            },
                            Err(err) => notify(Event::Error {
                                context: "保存附件".to_string(),
                                message: format!("{err:#}"),
                            }),
                        }
                    }
                    Err(message) => notify(Event::Error {
                        context: "连接 IMAP".to_string(),
                        message,
                    }),
                }
            }
            Job::Send { compose } => {
                notify(Event::Busy(true));
                match send_via_worker(&account, &password, &compose, &mut connection, &folder) {
                    Ok(summary) => {
                        notify(Event::Sent { summary });
                        // 发完刷新「已发送」
                        if let Some(connection) = connection.as_mut() {
                            let sent_folder = account.sent_folder.clone();
                            if let Ok((messages, uid_validity)) =
                                connection.fetch_headers(&sent_folder, 200, None)
                            {
                                let _ = cache.save(&CachedFolder {
                                    account: account.name.clone(),
                                    folder: sent_folder.clone(),
                                    uid_validity,
                                    fetched_at: crate::mail::now_rfc3339(),
                                    messages: messages.clone(),
                                });
                                notify(Event::Messages {
                                    folder: sent_folder,
                                    messages,
                                    uid_validity,
                                    from_cache: false,
                                });
                                // 回到用户原来所在的文件夹
                                let _ = connection.fetch_headers(&folder, 200, None);
                            }
                        }
                    }
                    Err(err) => notify(Event::Error {
                        context: "发送邮件".to_string(),
                        message: format!("{err:#}"),
                    }),
                }
                notify(Event::Busy(false));
            }
        }
    }
}

fn ensure_connection(
    account: &Account,
    password: &str,
    connection: &mut Option<ImapConnection>,
) -> Result<(), String> {
    if connection.is_none() {
        let mut conn = ImapConnection::connect(account, password).map_err(|e| format!("{e:#}"))?;
        // 先选一次 INBOX，避免部分服务器要求先 SELECT
        if let Err(err) = conn.select("INBOX") {
            return Err(format!("{err:#}"));
        }
        *connection = Some(conn);
    }
    Ok(())
}

fn send_via_worker(
    account: &Account,
    password: &str,
    compose: &ComposeMessage,
    connection: &mut Option<ImapConnection>,
    _current_folder: &str,
) -> anyhow::Result<String> {
    compose.validate().map_err(|e| anyhow::anyhow!(e))?;
    let mut attachments = Vec::new();
    for path in &compose.attachments {
        let data =
            std::fs::read(path).map_err(|e| anyhow::anyhow!("读取附件失败：{path}（{e}）"))?;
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
    let mut smtp = SmtpClient::connect(&account.smtp, &username, password)?;
    smtp.send(&account.email, &recipients, &raw)?;
    smtp.quit();

    if let Some(conn) = connection.as_mut() {
        if let Err(err) = conn.append(&account.sent_folder, &raw) {
            return Ok(format!(
                "已发送：{}（保存副本到「{}」失败：{err}）",
                compose.summary(),
                account.sent_folder
            ));
        }
    }
    Ok(format!("已发送：{}", compose.summary()))
}
