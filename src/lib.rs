//! RustMail 核心库：配置、密钥、MIME、IMAP/SMTP 协议、演示服务器与界面。

pub const APP_NAME: &str = "RustMail";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod config;
pub mod demo;
pub mod gui;
pub mod mail;
pub mod mcp;
pub mod mime;
pub mod model;
pub mod secrets;
pub mod service;
pub mod store;
pub mod worker;

/// 把协议/IO 错误转成对用户友好的中文提示。
pub fn friendly_error(context: &str, err: &anyhow::Error) -> String {
    let mut chain = err.to_string();
    for cause in err.chain().skip(1) {
        chain.push('：');
        chain.push_str(&cause.to_string());
    }
    if chain.is_empty() {
        context.to_string()
    } else {
        format!("{context}：{chain}")
    }
}
