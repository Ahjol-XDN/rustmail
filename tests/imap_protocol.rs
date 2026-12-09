//! IMAP 集成测试：用真实客户端代码驱动内置演示服务器，覆盖收信主链路。

use rustmail::demo::DemoServer;
use rustmail::mail::imap_client::ImapConnection;
use rustmail::mail::parse::parse_message;

#[test]
fn imap_full_flow_against_demo_server() {
    let server = DemoServer::start().expect("启动演示服务器");
    let account = server.account();
    let mut conn = ImapConnection::connect(&account, "").expect("IMAP 连接");

    // 文件夹
    let folders = conn.list_folders().expect("列文件夹");
    assert!(folders.iter().any(|f| f.name == "INBOX"), "缺少 INBOX");
    assert!(folders.iter().any(|f| f.name == "Sent"), "缺少 Sent");
    assert!(folders.iter().any(|f| f.name == "Drafts"), "缺少 Drafts");

    // 未读数
    let (unread, total) = conn.folder_counts("INBOX").expect("STATUS 查询");
    assert!(total >= 12, "INBOX 邮件数不足：{total}");
    assert!(unread > 0, "INBOX 应有未读邮件");

    // 列表（最新优先）
    let (messages, uid_validity) = conn.fetch_headers("INBOX", 5, None).expect("拉取邮件头");
    assert_eq!(messages.len(), 5);
    assert!(uid_validity >= 1);
    assert!(messages.iter().all(|m| !m.subject.is_empty()));
    assert!(messages[0].sort_key() >= messages[1].sort_key());
    assert!(messages[0].from.len() == 1);
    assert!(messages[0].date.is_some());

    // 正文
    let first = &messages[0];
    let raw = conn.fetch_raw(first.uid).expect("拉取正文");
    assert!(!raw.is_empty());
    let parsed = parse_message(&raw);
    assert!(!parsed.subject.is_empty());
    assert!(!parsed.text.trim().is_empty());

    // 标记已读
    conn.set_seen(first.uid, true).expect("设置已读");
    let (again, _) = conn.fetch_headers("INBOX", 5, None).expect("再次拉取");
    let updated = again
        .iter()
        .find(|m| m.uid == first.uid)
        .expect("找到刚标记的邮件");
    assert!(updated.is_seen(), "\\Seen 标记未生效");

    // 主题搜索
    let (found, _) = conn
        .fetch_headers("INBOX", 50, Some("周报"))
        .expect("搜索主题");
    assert!(!found.is_empty(), "按主题搜索应有结果");
    assert!(found.iter().all(|m| m.subject.contains("周报")));

    // APPEND 到已发送
    let appended = b"From: a@example.com\r\nTo: b@example.com\r\nSubject: appended-test\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nhello\r\n".to_vec();
    conn.append("Sent", &appended).expect("APPEND");
    let (sent, _) = conn.fetch_headers("Sent", 10, None).expect("拉取已发送");
    assert!(
        sent.iter().any(|m| m.subject == "appended-test"),
        "APPEND 的邮件没有出现在 Sent"
    );

    // 删除（打标记 + EXPUNGE）
    let target = messages[1].uid;
    conn.select("INBOX").expect("选择 INBOX");
    conn.delete(target, true).expect("删除邮件");
    let (after_delete, _) = conn.fetch_headers("INBOX", 100, None).expect("删除后拉取");
    assert!(
        after_delete.iter().all(|m| m.uid != target),
        "删除后仍能取到 UID {target}"
    );

    conn.logout();
}

#[test]
fn imap_unseen_search_and_counts() {
    let server = DemoServer::start().unwrap();
    let account = server.account();
    let mut conn = ImapConnection::connect(&account, "").unwrap();
    let unread = conn.unread_count("INBOX").expect("统计未读");
    assert!(unread > 0);

    let (messages, _) = conn.fetch_headers("INBOX", 100, None).unwrap();
    let unread_in_list = messages.iter().filter(|m| !m.is_seen()).count() as u32;
    assert_eq!(unread_in_list, unread, "未读数与列表中的未读数量不一致");
    conn.logout();
}
