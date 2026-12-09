//! MCP stdio 集成测试：真的启动 `rustmail-mcp --demo`，按 JSON-RPC 逐条调用工具。

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{json, Value};

const PROTOCOL_VERSION: &str = "2025-11-25";
const TIMEOUT: Duration = Duration::from_secs(30);

struct McpTestClient {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
}

impl McpTestClient {
    fn start(extra_args: &[&str]) -> Self {
        let mut args = vec!["--demo"];
        args.extend_from_slice(extra_args);
        let mut child = Command::new(env!("CARGO_BIN_EXE_rustmail-mcp"))
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("启动 rustmail-mcp 失败");

        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });

        let mut client = Self {
            child,
            stdin,
            lines: rx,
            next_id: 1,
        };
        client.initialize();
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.stdin, "{}", serde_json::to_string(&message).unwrap())
            .expect("写入 MCP 请求失败");
        self.stdin.flush().expect("flush 失败");
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));
        loop {
            let line = self
                .lines
                .recv_timeout(TIMEOUT)
                .unwrap_or_else(|_| panic!("等待 {method} 响应超时"));
            let value: Value = serde_json::from_str(&line).expect("响应不是合法 JSON");
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return value;
            }
            // 服务器的通知/日志行直接忽略
        }
    }

    fn initialize(&mut self) {
        let response = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "rustmail-tests", "version": "0.1.0" },
            }),
        );
        assert!(
            response.get("result").is_some(),
            "initialize 失败：{response}"
        );
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        self.request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
    }

    /// 取出工具返回的第一段文本，并解析成 JSON。
    fn tool_json(&mut self, name: &str, arguments: Value) -> Value {
        let response = self.call_tool(name, arguments);
        assert!(
            response.get("error").is_none(),
            "工具 {name} 返回协议错误：{response}"
        );
        let result = &response["result"];
        assert_ne!(
            result.get("isError").and_then(Value::as_bool),
            Some(true),
            "工具 {name} 返回业务错误：{result}"
        );
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("工具 {name} 没有文本内容：{result}"));
        serde_json::from_str(text)
            .unwrap_or_else(|err| panic!("工具 {name} 的文本不是 JSON（{err}）：{text}"))
    }
}

impl Drop for McpTestClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn mcp_lists_tools_and_roundtrips_mail() {
    let mut client = McpTestClient::start(&[]);

    // tools/list
    let tools = client.request("tools/list", json!({}));
    let names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .expect("tools 数组")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap_or_default().to_string())
        .collect();
    for expected in [
        "list_accounts",
        "list_folders",
        "list_messages",
        "get_message",
        "search_messages",
        "send_message",
        "mark_message",
        "delete_message",
        "save_attachment",
        "account_status",
    ] {
        assert!(
            names.iter().any(|name| name == expected),
            "缺少工具 {expected}：{names:?}"
        );
    }
    assert!(names.len() >= 10);

    // list_accounts
    let accounts = client.tool_json("list_accounts", json!({}));
    assert_eq!(accounts["accounts"][0]["name"], "demo");

    // list_folders
    let folders = client.tool_json("list_folders", json!({ "account": "demo" }));
    assert!(folders["folders"]
        .as_array()
        .unwrap()
        .iter()
        .any(|folder| folder["name"] == "INBOX"));

    // list_messages
    let list = client.tool_json(
        "list_messages",
        json!({ "account": "demo", "folder": "INBOX", "limit": 5 }),
    );
    let messages = list["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 5);
    let uid = messages[0]["uid"].as_u64().expect("uid") as u32;

    // get_message
    let message = client.tool_json(
        "get_message",
        json!({ "account": "demo", "folder": "INBOX", "uid": uid }),
    );
    assert!(!message["subject"].as_str().unwrap_or_default().is_empty());
    assert!(!message["text"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .is_empty());

    // search_messages
    let found = client.tool_json(
        "search_messages",
        json!({ "account": "demo", "folder": "INBOX", "query": "周报" }),
    );
    assert!(!found["messages"].as_array().unwrap().is_empty());

    // mark_message + delete_message
    let marked = client.tool_json(
        "mark_message",
        json!({ "account": "demo", "folder": "INBOX", "uid": uid, "seen": false }),
    );
    assert_eq!(marked["ok"], Value::Bool(true));

    // send_message
    let sent = client.tool_json(
        "send_message",
        json!({
            "account": "demo",
            "to": "target@example.com",
            "subject": "MCP 发出的邮件",
            "body": "由 MCP 工具调用发送。",
        }),
    );
    assert_eq!(sent["sent"], Value::Bool(true));

    // 发完之后 Sent 里能看到
    let sent_list = client.tool_json(
        "list_messages",
        json!({ "account": "demo", "folder": "Sent", "limit": 10 }),
    );
    let subjects: Vec<&str> = sent_list["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["subject"].as_str())
        .collect();
    assert!(
        subjects.contains(&"MCP 发出的邮件"),
        "已发送里没有新邮件：{subjects:?}"
    );

    // account_status（演示服务器可用）
    let status = client.tool_json("account_status", json!({ "account": "demo" }));
    assert_eq!(status["ok"], Value::Bool(true));

    // delete_message
    let deleted = client.tool_json(
        "delete_message",
        json!({ "account": "demo", "folder": "INBOX", "uid": uid, "expunge": true }),
    );
    assert_eq!(deleted["ok"], Value::Bool(true));
}

#[test]
fn mcp_read_only_blocks_writes() {
    let mut client = McpTestClient::start(&["--read-only"]);
    let response = client.call_tool(
        "delete_message",
        json!({ "account": "demo", "folder": "INBOX", "uid": 1 }),
    );
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_ne!(
        response["result"]["isError"].as_bool(),
        Some(false),
        "只读模式下应拒绝删除"
    );
    assert!(
        text.contains("只读") || response["result"]["isError"].as_bool() == Some(true),
        "只读提示不符合预期：{response}"
    );

    // 读操作仍然可用
    let list = client.tool_json(
        "list_messages",
        json!({ "account": "demo", "folder": "INBOX", "limit": 2 }),
    );
    assert_eq!(list["messages"].as_array().unwrap().len(), 2);
}

#[test]
fn mcp_send_dry_run_does_not_deliver() {
    let mut client = McpTestClient::start(&[]);
    let dry = client.tool_json(
        "send_message",
        json!({
            "account": "demo",
            "to": "nobody@example.com",
            "subject": "dry-run",
            "body": "should not be sent",
            "dry_run": true,
        }),
    );
    assert_eq!(dry["dry_run"], Value::Bool(true));

    let sent_list = client.tool_json(
        "list_messages",
        json!({ "account": "demo", "folder": "Sent", "limit": 20 }),
    );
    let subjects: Vec<&str> = sent_list["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["subject"].as_str())
        .collect();
    assert!(!subjects.contains(&"dry-run"));
}
