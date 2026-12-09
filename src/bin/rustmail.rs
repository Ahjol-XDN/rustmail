//! `rustmail`：命令行入口（收信、发信、账户管理与演示服务器）。

use std::io::Write;
use std::path::PathBuf;

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::json;

use rustmail::config::{self, Account, ServerConfig, TlsMode};
use rustmail::demo::DemoServer;
use rustmail::mime::human_size;
use rustmail::model::ComposeMessage;
use rustmail::service::MailService;

#[derive(Parser, Debug)]
#[command(name = "rustmail", version, about = "RustMail 邮件客户端（CLI）")]
struct Cli {
    /// 数据目录（默认 %APPDATA%\rustmail）
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// 以 JSON 输出结果
    #[arg(long, global = true)]
    json: bool,
    /// 使用内置演示服务器（无需账户与密码）
    #[arg(long, global = true)]
    demo: bool,
    /// 演示服务器 IMAP 端口（0 = 随机）
    #[arg(long, global = true, default_value_t = 0)]
    imap_port: u16,
    /// 演示服务器 SMTP 端口（0 = 随机）
    #[arg(long, global = true, default_value_t = 0)]
    smtp_port: u16,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// 启动图形界面
    Gui {
        /// 渲染后端
        #[arg(long, default_value = "glow")]
        renderer: String,
    },
    /// 账户管理
    Accounts {
        #[command(subcommand)]
        command: AccountsCmd,
    },
    /// 列出文件夹
    Folders {
        #[arg(long)]
        account: Option<String>,
    },
    /// 列出邮件
    List {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        folder: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        /// 只看未读
        #[arg(long)]
        unread: bool,
        /// 按主题关键词搜索
        #[arg(long)]
        query: Option<String>,
    },
    /// 阅读一封邮件
    Read {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        folder: String,
        #[arg(long)]
        uid: u32,
        /// 输出原始报文
        #[arg(long)]
        raw: bool,
        /// 保存第 N 个附件（从 0 开始），需配合 --out
        #[arg(long)]
        attachment: Option<usize>,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// 发送一封纯文本邮件
    Send {
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        to: String,
        #[arg(long)]
        cc: Option<String>,
        #[arg(long)]
        subject: String,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        body_file: Option<PathBuf>,
        #[arg(long = "attach")]
        attachments: Vec<PathBuf>,
    },
    /// 标记已读/未读
    Mark {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        folder: String,
        #[arg(long)]
        uid: u32,
        /// 标记为未读（默认标记为已读）
        #[arg(long)]
        unread: bool,
    },
    /// 删除邮件
    Delete {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        folder: String,
        #[arg(long)]
        uid: u32,
        /// 立即彻底删除（EXPUNGE）
        #[arg(long)]
        expunge: bool,
    },
    /// 前台运行内置演示服务器，便于用其它客户端连接
    DemoServer {
        #[arg(long, default_value_t = 1143)]
        imap_port: u16,
        #[arg(long, default_value_t = 1025)]
        smtp_port: u16,
    },
    /// 以 MCP stdio 服务器方式运行
    Mcp {
        /// 只读模式
        #[arg(long)]
        read_only: bool,
    },
}

#[derive(Subcommand, Debug)]
#[allow(clippy::large_enum_variant)]
enum AccountsCmd {
    /// 列出账户
    List,
    /// 添加/更新账户
    Add {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        email: Option<String>,
        #[arg(long)]
        display_name: Option<String>,
        #[arg(long)]
        imap_host: Option<String>,
        #[arg(long, default_value_t = 993)]
        imap_port: u16,
        #[arg(long, default_value = "implicit")]
        imap_tls: String,
        #[arg(long)]
        imap_user: Option<String>,
        #[arg(long)]
        smtp_host: Option<String>,
        #[arg(long, default_value_t = 465)]
        smtp_port: u16,
        #[arg(long, default_value = "implicit")]
        smtp_tls: String,
        #[arg(long)]
        smtp_user: Option<String>,
        #[arg(long, default_value = "Sent")]
        sent_folder: String,
        #[arg(long)]
        password: Option<String>,
        #[arg(long)]
        insecure: bool,
    },
    /// 删除账户
    Remove {
        #[arg(long)]
        name: String,
    },
    /// 测试账户连接
    Test {
        #[arg(long)]
        name: Option<String>,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err(err) = run(cli) {
        eprintln!("错误：{err:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    let json_output = cli.json;

    // 演示服务器独立运行，不需要 MailService
    if let Cmd::DemoServer {
        imap_port,
        smtp_port,
    } = cli.command
    {
        let server = DemoServer::start_on(imap_port, smtp_port)?;
        eprintln!(
            "演示服务器已启动：IMAP 127.0.0.1:{} / SMTP 127.0.0.1:{}",
            server.imap_port, server.smtp_port
        );
        eprintln!("账户示例（明文，无认证）：imap_host=127.0.0.1 imap_port={} smtp_host=127.0.0.1 smtp_port={}", server.imap_port, server.smtp_port);
        eprintln!("按 Ctrl+C 退出");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }

    let home = cli.config.clone().unwrap_or_else(config::home_dir);
    let mut service = if cli.demo {
        if cli.imap_port > 0 || cli.smtp_port > 0 {
            MailService::demo_on_ports(cli.imap_port, cli.smtp_port)?
        } else {
            MailService::demo()?
        }
    } else {
        MailService::open(home)?
    };

    match cli.command {
        Cmd::Gui { renderer } => {
            let renderer = match renderer.to_ascii_lowercase().as_str() {
                "wgpu" => eframe::Renderer::Wgpu,
                _ => eframe::Renderer::Glow,
            };
            rustmail::gui::launch(service, cli.demo, renderer)
                .map_err(|err| anyhow!("启动图形界面失败：{err:?}"))?;
            Ok(())
        }
        Cmd::Mcp { read_only } => rustmail::mcp::run(service, read_only),
        Cmd::Accounts { command } => accounts_command(&mut service, command, json_output),
        Cmd::Folders { account } => {
            let account = resolve_account(&service, account.as_deref())?;
            let folders = service.list_folders(&account)?;
            if json_output {
                print_json(&json!({
                    "account": account,
                    "folders": folders.iter().map(|folder| json!({
                        "name": folder.name,
                        "display_name": folder.display_name(),
                        "unread": folder.unread,
                        "total": folder.total,
                    })).collect::<Vec<_>>(),
                }));
            } else {
                println!("{:<6} {:<20} {:<8} IMAP 名称", "未读", "文件夹", "总数");
                for folder in &folders {
                    println!(
                        "{:<6} {:<20} {:<8} {}",
                        folder.unread.unwrap_or(0),
                        folder.display_name(),
                        folder.total.unwrap_or(0),
                        folder.name
                    );
                }
            }
            Ok(())
        }
        Cmd::List {
            account,
            folder,
            limit,
            offset,
            unread,
            query,
        } => {
            let account = resolve_account(&service, account.as_deref())?;
            let messages = service.list_messages(
                &account,
                &folder,
                limit,
                offset,
                unread,
                query.as_deref(),
            )?;
            if json_output {
                print_json(&json!({ "account": account, "folder": folder, "messages": messages }));
            } else {
                println!("{:<8} {:<17} {:<24} 主题", "UID", "时间", "发件人");
                for message in &messages {
                    println!(
                        "{:<8} {:<17} {:<24} {}{}",
                        message.uid,
                        message.date_local(),
                        truncate(&message.from_display(), 22),
                        if message.is_seen() { "" } else { "[未读] " },
                        message.subject_or_placeholder()
                    );
                }
                println!("共 {} 封", messages.len());
            }
            Ok(())
        }
        Cmd::Read {
            account,
            folder,
            uid,
            raw,
            attachment,
            out,
        } => {
            let account = resolve_account(&service, account.as_deref())?;
            if let Some(index) = attachment {
                let out = out.ok_or_else(|| anyhow!("--attachment 需要配合 --out 指定保存路径"))?;
                let path = service.save_attachment(&account, &folder, uid, index, &out)?;
                if json_output {
                    print_json(&json!({ "saved": path.display().to_string() }));
                } else {
                    println!("附件已保存：{}", path.display());
                }
                return Ok(());
            }
            let fetched = service.fetch_message(&account, &folder, uid)?;
            if raw {
                print!("{}", String::from_utf8_lossy(&fetched.raw));
                return Ok(());
            }
            let parsed = fetched.parsed;
            if json_output {
                print_json(&json!({
                    "account": account,
                    "folder": folder,
                    "uid": uid,
                    "subject": parsed.subject,
                    "from": parsed.from.iter().map(|a| a.display()).collect::<Vec<_>>(),
                    "to": parsed.to.iter().map(|a| a.display()).collect::<Vec<_>>(),
                    "date": parsed.date,
                    "text": parsed.text,
                    "attachments": parsed.attachments,
                }));
            } else {
                println!("主题：{}", parsed.subject);
                println!(
                    "发件人：{}",
                    parsed
                        .from
                        .iter()
                        .map(|a| a.display())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                println!(
                    "收件人：{}",
                    parsed
                        .to
                        .iter()
                        .map(|a| a.display())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                println!(
                    "时间：{}",
                    parsed.date.clone().unwrap_or_else(|| "未知".into())
                );
                if !parsed.attachments.is_empty() {
                    println!(
                        "附件：{}",
                        parsed
                            .attachments
                            .iter()
                            .map(|a| format!("[{}] {}（{}）", a.index, a.name, human_size(a.size)))
                            .collect::<Vec<_>>()
                            .join("，")
                    );
                }
                println!("{}", "-".repeat(60));
                println!("{}", parsed.text);
            }
            Ok(())
        }
        Cmd::Send {
            account,
            to,
            cc,
            subject,
            body,
            body_file,
            attachments,
        } => {
            let account = resolve_account(&service, account.as_deref())?;
            let body = match (body, body_file) {
                (Some(body), _) => body,
                (None, Some(path)) => std::fs::read_to_string(&path)
                    .with_context(|| format!("读取正文文件失败：{}", path.display()))?,
                (None, None) => return Err(anyhow!("请用 --body 或 --body-file 提供正文")),
            };
            let compose = ComposeMessage {
                to,
                cc: cc.unwrap_or_default(),
                subject,
                body,
                attachments: attachments
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect(),
            };
            let outcome = service.send(&account, &compose)?;
            if json_output {
                print_json(&json!({
                    "ok": true,
                    "summary": outcome.summary,
                    "recipients": outcome.recipients,
                    "warning": outcome.warning,
                }));
            } else {
                println!("已发送：{}", outcome.summary);
                if let Some(warning) = outcome.warning {
                    eprintln!("提示：{warning}");
                }
            }
            Ok(())
        }
        Cmd::Mark {
            account,
            folder,
            uid,
            unread,
        } => {
            let account = resolve_account(&service, account.as_deref())?;
            let seen = !unread;
            service.set_seen(&account, &folder, uid, seen)?;
            if json_output {
                print_json(&json!({ "ok": true, "uid": uid, "seen": seen }));
            } else {
                println!("UID {uid} 已标记为{}", if seen { "已读" } else { "未读" });
            }
            Ok(())
        }
        Cmd::Delete {
            account,
            folder,
            uid,
            expunge,
        } => {
            let account = resolve_account(&service, account.as_deref())?;
            service.delete(&account, &folder, uid, expunge)?;
            if json_output {
                print_json(&json!({ "ok": true, "uid": uid, "expunged": expunge }));
            } else {
                println!(
                    "UID {uid} 已删除{}",
                    if expunge {
                        "（已彻底删除）"
                    } else {
                        "（已打删除标记）"
                    }
                );
            }
            Ok(())
        }
        Cmd::DemoServer { .. } => unreachable!("演示服务器在上方已处理"),
    }
}

fn accounts_command(
    service: &mut MailService,
    command: AccountsCmd,
    json_output: bool,
) -> Result<()> {
    match command {
        AccountsCmd::List => {
            if json_output {
                print_json(&json!({
                    "accounts": service.accounts().iter().map(|account| json!({
                        "name": account.name,
                        "email": account.email,
                        "imap": format!("{}:{}", account.imap.host, account.imap.port),
                        "smtp": format!("{}:{}", account.smtp.host, account.smtp.port),
                        "has_password": service.has_password(&account.name),
                    })).collect::<Vec<_>>(),
                }));
            } else if service.accounts().is_empty() {
                println!("还没有配置账户。运行 `rustmail accounts add` 添加。");
            } else {
                println!("{:<12} {:<28} {:<28} 密码", "名称", "邮箱", "IMAP");
                for account in service.accounts() {
                    println!(
                        "{:<12} {:<28} {:<28} {}",
                        account.name,
                        account.email,
                        format!("{}:{}", account.imap.host, account.imap.port),
                        if service.has_password(&account.name) {
                            "已保存"
                        } else {
                            "缺失"
                        }
                    );
                }
            }
            Ok(())
        }
        AccountsCmd::Add {
            name,
            email,
            display_name,
            imap_host,
            imap_port,
            imap_tls,
            imap_user,
            smtp_host,
            smtp_port,
            smtp_tls,
            smtp_user,
            sent_folder,
            password,
            insecure,
        } => {
            let interactive =
                name.is_none() || email.is_none() || imap_host.is_none() || smtp_host.is_none();
            let name = match name {
                Some(name) => name,
                None => prompt("账户名（用于 CLI/MCP 指定，如 work）", None)?,
            };
            let email = match email {
                Some(email) => email,
                None => prompt("邮箱地址", None)?,
            };
            let display_name = match display_name {
                Some(display_name) => display_name,
                None if interactive => prompt("显示名（可留空）", Some(""))?,
                None => String::new(),
            };
            let imap_host = match imap_host {
                Some(host) => host,
                None => prompt("IMAP 服务器", None)?,
            };
            let smtp_host = match smtp_host {
                Some(host) => host,
                None => prompt("SMTP 服务器", None)?,
            };
            let account = Account {
                name: name.clone(),
                email,
                display_name,
                sent_folder,
                refresh_secs: 60,
                imap: ServerConfig {
                    host: imap_host,
                    port: imap_port,
                    tls: parse_tls(&imap_tls)?,
                    username: imap_user.unwrap_or_default(),
                    insecure,
                },
                smtp: ServerConfig {
                    host: smtp_host,
                    port: smtp_port,
                    tls: parse_tls(&smtp_tls)?,
                    username: smtp_user.unwrap_or_default(),
                    insecure,
                },
            };
            let password = match password {
                Some(password) => Some(password),
                None if interactive => {
                    let value =
                        rpassword::prompt_password("密码 / 客户端授权码（可留空，稍后再存）：")?;
                    Some(value)
                }
                None => None,
            };
            service.upsert_account(
                account.clone(),
                password.as_deref().filter(|p| !p.is_empty()),
            )?;
            if json_output {
                print_json(&json!({ "ok": true, "account": account.name }));
            } else {
                println!(
                    "账户 {} 已保存到 {}",
                    account.name,
                    service.config_path_display()
                );
                if password.as_deref().unwrap_or("").is_empty() {
                    println!("提示：密码为空，可稍后运行 `rustmail accounts add` 重新保存或在 GUI 设置里填写。");
                }
            }
            Ok(())
        }
        AccountsCmd::Remove { name } => {
            service.remove_account(&name)?;
            if json_output {
                print_json(&json!({ "ok": true, "removed": name }));
            } else {
                println!("账户 {name} 已删除（含本地缓存与密码）");
            }
            Ok(())
        }
        AccountsCmd::Test { name } => {
            let name = resolve_account(service, name.as_deref())?;
            let detail = service.test_connection(&name)?;
            if json_output {
                print_json(&json!({ "ok": true, "account": name, "detail": detail }));
            } else {
                println!("账户 {name}：{detail}");
            }
            Ok(())
        }
    }
}

fn resolve_account(service: &MailService, name: Option<&str>) -> Result<String> {
    if let Some(name) = name {
        return Ok(name.to_string());
    }
    match service.accounts() {
        [only] => Ok(only.name.clone()),
        [] => Err(anyhow!(
            "还没有配置账户：运行 `rustmail accounts add`，或用 `rustmail --demo list --account demo` 体验"
        )),
        many => Err(anyhow!(
            "有多个账户，请用 --account 指定：{}",
            many.iter()
                .map(|account| account.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn parse_tls(value: &str) -> Result<TlsMode> {
    match value.to_ascii_lowercase().as_str() {
        "implicit" | "tls" | "ssl" => Ok(TlsMode::Implicit),
        "starttls" | "start" => Ok(TlsMode::Starttls),
        "none" | "plain" => Ok(TlsMode::None),
        other => Err(anyhow!(
            "未知的加密方式：{other}（可选 implicit / starttls / none）"
        )),
    }
}

fn prompt(label: &str, default: Option<&str>) -> Result<String> {
    match default {
        Some(default) if !default.is_empty() => print!("{label} [{default}]: "),
        _ => print!("{label}: "),
    }
    std::io::stdout().flush().ok();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .context("读取标准输入失败")?;
    let value = line.trim().to_string();
    Ok(if value.is_empty() {
        default.unwrap_or("").to_string()
    } else {
        value
    })
}

fn print_json(value: &serde_json::Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => println!("{text}"),
        Err(err) => eprintln!("序列化 JSON 失败：{err}"),
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
