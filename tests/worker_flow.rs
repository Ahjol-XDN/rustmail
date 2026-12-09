//! GUI 后台线程（worker）集成测试：无界面环境下验证收信、读信与发信事件流。

use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use rustmail::demo::DemoServer;
use rustmail::model::ComposeMessage;
use rustmail::worker::{AccountWorker, Event, Job};

fn wait_for(worker: &AccountWorker, predicate: impl Fn(&Event) -> bool) -> Event {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "等待 worker 事件超时（事件未到达）"
        );
        match worker.event_rx.recv_timeout(remaining) {
            Ok(event) => {
                if predicate(&event) {
                    return event;
                }
            }
            Err(RecvTimeoutError::Timeout) => panic!("等待 worker 事件超时"),
            Err(RecvTimeoutError::Disconnected) => panic!("worker 事件通道已断开"),
        }
    }
}

#[test]
fn worker_refreshes_reads_and_sends() {
    let server = DemoServer::start().expect("启动演示服务器");
    let account = server.account();
    let cache_root = std::env::temp_dir().join(format!(
        "rustmail-worker-test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let ctx = egui::Context::default();
    let worker = AccountWorker::spawn(account, String::new(), cache_root.clone(), ctx);

    // 1) 刷新文件夹
    worker.send(Job::RefreshFolders);
    let folders = wait_for(&worker, |event| matches!(event, Event::Folders(_)));
    let folder_count = match folders {
        Event::Folders(folders) => folders.len(),
        _ => unreachable!(),
    };
    assert!(folder_count >= 5, "文件夹数量不足：{folder_count}");

    // 2) 选中 INBOX 并拿到列表
    worker.send(Job::SelectFolder {
        folder: "INBOX".to_string(),
        limit: 5,
        query: None,
    });
    let messages = wait_for(&worker, |event| {
        matches!(
            event,
            Event::Messages {
                from_cache: false,
                ..
            }
        )
    });
    let first_uid = match &messages {
        Event::Messages { messages, .. } => {
            assert_eq!(messages.len(), 5);
            assert!(!messages[0].subject.is_empty());
            messages[0].uid
        }
        _ => unreachable!(),
    };

    // 3) 读取正文
    worker.send(Job::LoadBody { uid: first_uid });
    let body = wait_for(&worker, |event| matches!(event, Event::Body { .. }));
    match body {
        Event::Body { message, .. } => {
            assert!(!message.text.trim().is_empty(), "正文为空");
        }
        _ => unreachable!(),
    }

    // 4) 标记已读
    worker.send(Job::SetSeen {
        uid: first_uid,
        seen: true,
    });
    wait_for(&worker, |event| matches!(event, Event::Flags { seen: true, .. }));

    // 5) 发信
    let compose = ComposeMessage {
        to: "worker-test@example.com".to_string(),
        cc: String::new(),
        subject: "来自 GUI 工作线程的邮件".to_string(),
        body: "这封邮件由 GUI 后台线程发送。".to_string(),
        attachments: Vec::new(),
    };
    worker.send(Job::Send { compose });
    wait_for(&worker, |event| matches!(event, Event::Sent { .. }));

    // 6) 演示服务器确实收到了
    let store = server.store();
    let store = store.lock().unwrap();
    let sent = store.messages("Sent");
    let found = sent.iter().any(|message| {
        let parsed = rustmail::mail::parse::parse_message(&message.raw);
        parsed.subject == "来自 GUI 工作线程的邮件"
    });
    assert!(found, "演示服务器没有收到 worker 发出的邮件");

    let _ = std::fs::remove_dir_all(&cache_root);
}
