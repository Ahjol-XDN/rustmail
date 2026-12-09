//! CLI 冒烟测试：在演示模式下运行真实可执行文件，校验 JSON 输出。

use std::process::Command;

use serde_json::Value;

fn run(args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_rustmail"))
        .args(args)
        .output()
        .expect("运行 rustmail 失败");
    assert!(
        output.status.success(),
        "rustmail {:?} 退出码 {:?}\nstderr: {}",
        args,
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "rustmail {:?} 的输出不是 JSON：{err}\nstdout: {}",
            args,
            String::from_utf8_lossy(&output.stdout)
        )
    })
}

#[test]
fn cli_lists_folders_and_messages_in_demo_mode() {
    let folders = run(&["--demo", "--json", "folders", "--account", "demo"]);
    let names: Vec<&str> = folders["folders"]
        .as_array()
        .expect("folders 数组")
        .iter()
        .filter_map(|folder| folder["name"].as_str())
        .collect();
    assert!(names.contains(&"INBOX"), "缺少 INBOX：{names:?}");
    assert!(names.contains(&"Sent"), "缺少 Sent：{names:?}");

    let list = run(&[
        "--demo",
        "--json",
        "list",
        "--account",
        "demo",
        "--limit",
        "5",
    ]);
    let messages = list["messages"].as_array().expect("messages 数组");
    assert_eq!(messages.len(), 5, "limit=5 应返回 5 封");
    assert!(!messages[0]["subject"]
        .as_str()
        .unwrap_or_default()
        .is_empty());
    assert!(messages[0]["uid"].as_u64().unwrap_or(0) > 0);
}

#[test]
fn cli_reads_marks_and_deletes() {
    let list = run(&[
        "--demo",
        "--json",
        "list",
        "--account",
        "demo",
        "--limit",
        "3",
    ]);
    let uid = list["messages"][0]["uid"].as_u64().expect("uid") as u32;

    let read = run(&[
        "--demo",
        "--json",
        "read",
        "--account",
        "demo",
        "--uid",
        &uid.to_string(),
    ]);
    assert!(!read["text"].as_str().unwrap_or_default().trim().is_empty());
    assert!(!read["subject"].as_str().unwrap_or_default().is_empty());

    let mark = run(&[
        "--demo",
        "--json",
        "mark",
        "--account",
        "demo",
        "--uid",
        &uid.to_string(),
        "--unread",
    ]);
    assert_eq!(mark["ok"], Value::Bool(true));
    assert_eq!(mark["seen"], Value::Bool(false));

    let delete = run(&[
        "--demo",
        "--json",
        "delete",
        "--account",
        "demo",
        "--uid",
        &uid.to_string(),
        "--expunge",
    ]);
    assert_eq!(delete["ok"], Value::Bool(true));
}

#[test]
fn cli_sends_mail() {
    let result = run(&[
        "--demo",
        "--json",
        "send",
        "--account",
        "demo",
        "--to",
        "someone@example.com",
        "--subject",
        "来自 CLI 的测试邮件",
        "--body",
        "你好，这是 CLI 冒烟测试。",
    ]);
    assert_eq!(result["ok"], Value::Bool(true));
    let recipients = result["recipients"].as_array().expect("recipients");
    assert_eq!(recipients.len(), 1);
    assert_eq!(recipients[0], "someone@example.com");
}

#[test]
fn cli_reports_missing_account_as_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_rustmail"))
        .args(["--demo", "list", "--account", "nope"])
        .output()
        .expect("运行 rustmail 失败");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("nope"), "错误信息里应包含账户名：{stderr}");
}

#[test]
fn cli_help_and_version_work() {
    for args in [["--help"], ["--version"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_rustmail"))
            .args(args)
            .output()
            .expect("运行 rustmail 失败");
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
    }
}
