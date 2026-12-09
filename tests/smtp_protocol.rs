//! SMTP 集成测试：客户端真实投递到演示服务器，并验证落库内容可被正确解析。

use rustmail::demo::DemoServer;
use rustmail::mail::parse::parse_message;
use rustmail::mail::smtp::SmtpClient;
use rustmail::mime::{build_message, BuildParams};
use rustmail::model::{Address, OutgoingAttachment};

#[test]
fn smtp_delivers_message_to_demo_server() {
    let server = DemoServer::start().expect("启动演示服务器");
    let account = server.account();

    let from = Address::new(Some("演示用户".to_string()), "demo@rustmail.local");
    let to = vec![Address::new(Some("收件人".to_string()), "to@example.com")];
    let attachments = vec![OutgoingAttachment {
        file_name: "附件.txt".to_string(),
        data: "附件内容".as_bytes().to_vec(),
    }];
    let mut params = BuildParams::new(&from, &to, "SMTP 链路测试", "这是一封测试邮件。");
    params.attachments = &attachments;
    let raw = build_message(&params);

    let mut client = SmtpClient::connect(&account.smtp, "demo", "").expect("SMTP 连接");
    let recipients = vec!["to@example.com".to_string()];
    client
        .send("demo@rustmail.local", &recipients, &raw)
        .expect("SMTP 发送");
    client.quit();

    let store = server.store();
    let store = store.lock().unwrap();
    let sent = store.messages("Sent");
    assert!(!sent.is_empty(), "演示服务器没有收到邮件");
    let last = sent.last().unwrap();
    let parsed = parse_message(&last.raw);
    assert_eq!(parsed.subject, "SMTP 链路测试");
    assert_eq!(parsed.from[0].addr, "demo@rustmail.local");
    assert_eq!(parsed.to[0].addr, "to@example.com");
    assert!(parsed.text.contains("这是一封测试邮件"));
    assert_eq!(parsed.attachments.len(), 1);
    assert_eq!(parsed.attachments[0].name, "附件.txt");
}

#[test]
fn smtp_rejects_when_no_recipients() {
    let server = DemoServer::start().unwrap();
    let account = server.account();
    let mut client = SmtpClient::connect(&account.smtp, "demo", "").unwrap();
    let result = client.send("demo@rustmail.local", &[], b"x\r\n");
    assert!(result.is_err());
}
