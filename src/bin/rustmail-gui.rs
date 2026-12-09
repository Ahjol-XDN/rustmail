//! `rustmail-gui`：桌面界面入口。

use std::path::PathBuf;

use clap::{Parser, ValueEnum};

use rustmail::config;
use rustmail::gui;
use rustmail::service::MailService;

#[derive(Parser, Debug)]
#[command(
    name = "rustmail-gui",
    version,
    about = "RustMail 桌面邮件客户端（egui）"
)]
struct Args {
    /// 数据目录（默认 %APPDATA%\rustmail）
    #[arg(long)]
    config: Option<PathBuf>,
    /// 使用内置演示服务器，无需任何账户与密码
    #[arg(long)]
    demo: bool,
    /// 渲染后端
    #[arg(long, value_enum, default_value_t = Renderer::Glow)]
    renderer: Renderer,
    /// 演示服务器 IMAP 端口（0 = 随机）
    #[arg(long, default_value_t = 0)]
    imap_port: u16,
    /// 演示服务器 SMTP 端口（0 = 随机）
    #[arg(long, default_value_t = 0)]
    smtp_port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Renderer {
    Glow,
    Wgpu,
}

impl Renderer {
    fn to_eframe(self) -> eframe::Renderer {
        match self {
            Renderer::Glow => eframe::Renderer::Glow,
            Renderer::Wgpu => eframe::Renderer::Wgpu,
        }
    }
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let (service, demo) = if args.demo {
        let service = if args.imap_port > 0 || args.smtp_port > 0 {
            MailService::demo_on_ports(args.imap_port, args.smtp_port)?
        } else {
            MailService::demo()?
        };
        let server = service
            .demo_server()
            .map(|server| (server.imap_port, server.smtp_port));
        if let Some((imap, smtp)) = server {
            eprintln!("演示服务器已启动：IMAP 127.0.0.1:{imap} / SMTP 127.0.0.1:{smtp}");
        }
        (service, true)
    } else {
        let home = args.config.unwrap_or_else(config::home_dir);
        (MailService::open(home)?, false)
    };

    gui::launch(service, demo, args.renderer.to_eframe())
        .map_err(|err| anyhow::anyhow!("启动图形界面失败：{err:?}"))?;
    Ok(())
}
