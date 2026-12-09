//! `rustmail-mcp`：以 stdio 方式运行 MCP 服务器，供 AI 代理调用邮箱能力。

use std::path::PathBuf;

use clap::Parser;

use rustmail::config;
use rustmail::mcp;
use rustmail::service::MailService;

#[derive(Parser, Debug)]
#[command(name = "rustmail-mcp", version, about = "RustMail MCP 服务器（stdio）")]
struct Args {
    /// 数据目录（默认 %APPDATA%\rustmail）
    #[arg(long)]
    config: Option<PathBuf>,
    /// 使用内置演示服务器（便于本地联调）
    #[arg(long)]
    demo: bool,
    /// 只读模式：禁止发信、删除、标记
    #[arg(long)]
    read_only: bool,
    #[arg(long, default_value_t = 0)]
    imap_port: u16,
    #[arg(long, default_value_t = 0)]
    smtp_port: u16,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let service = if args.demo {
        if args.imap_port > 0 || args.smtp_port > 0 {
            MailService::demo_on_ports(args.imap_port, args.smtp_port)?
        } else {
            MailService::demo()?
        }
    } else {
        let home = args.config.unwrap_or_else(config::home_dir);
        MailService::open(home)?
    };

    // stdout 只能输出 MCP 协议数据，所有提示走 stderr。
    eprintln!(
        "rustmail-mcp v{} 就绪（{} 个账户{}）",
        rustmail::APP_VERSION,
        service.accounts().len(),
        if args.read_only {
            "，只读模式"
        } else {
            ""
        }
    );
    mcp::run(service, args.read_only)
}
