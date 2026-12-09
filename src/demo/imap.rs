//! 演示用 IMAP 服务器：实现本客户端用到的 RFC 3501 子集（明文，仅监听 127.0.0.1）。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::demo::store::Store;
use crate::mail::parse::parse_headers;

const CAPABILITY: &str = "IMAP4rev1 AUTH=PLAIN";

/// 设置 `RUSTMAIL_IMAP_TRACE=1` 可把演示服务器的收发打印到 stderr，便于排查协议问题。
fn trace_enabled() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var("RUSTMAIL_IMAP_TRACE").ok().as_deref() == Some("1"))
}

fn trace_line(direction: char, line: &str) {
    if trace_enabled() {
        eprintln!("[imap {direction}] {line}");
    }
}

/// 启动一条连接的处理循环；返回时连接关闭。
pub fn handle_connection(stream: TcpStream, store: Arc<Mutex<Store>>) {
    // 监听套接字是非阻塞的，Windows 上 accept 出来的连接会继承该标志。
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3600)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3600)));
    let mut session = Session {
        stream,
        store,
        selected: None,
    };
    session.run();
}

struct Session {
    stream: TcpStream,
    store: Arc<Mutex<Store>>,
    selected: Option<String>,
}

impl Session {
    fn run(&mut self) {
        if self
            .write_line(&format!(
                "* OK [CAPABILITY {CAPABILITY}] RustMail 演示 IMAP 服务就绪"
            ))
            .is_err()
        {
            return;
        }
        loop {
            let line = match self.read_line() {
                Ok(Some(line)) => line,
                _ => return,
            };
            trace_line('C', &line);
            let line = line.trim_end().to_string();
            if line.is_empty() {
                continue;
            }
            let Some((tag, command)) = split_tag(&line) else {
                let _ = self.write_line("* BAD 缺少命令标签");
                continue;
            };
            let tag = tag.to_string();
            let upper = command.to_ascii_uppercase();
            let outcome = if upper.starts_with("CAPABILITY") {
                self.capability(&tag)
            } else if upper.starts_with("LOGIN") {
                self.write_ok(&tag, "LOGIN completed")
            } else if upper.starts_with("LOGOUT") {
                let _ = self.write_line("* BYE RustMail 演示服务再见");
                let _ = self.write_ok(&tag, "LOGOUT completed");
                return;
            } else if upper.starts_with("NOOP") {
                self.write_ok(&tag, "NOOP completed")
            } else if upper.starts_with("LIST") || upper.starts_with("LSUB") {
                self.list(&tag)
            } else if upper.starts_with("SELECT ") || upper.starts_with("EXAMINE ") {
                self.select(&tag, command)
            } else if upper.starts_with("STATUS ") {
                self.status(&tag, command)
            } else if upper.starts_with("UID FETCH ") {
                self.uid_fetch(&tag, &command["UID FETCH ".len()..])
            } else if upper.starts_with("UID SEARCH") {
                self.uid_search(&tag, &command["UID SEARCH".len()..])
            } else if upper.starts_with("UID STORE ") {
                self.uid_store(&tag, &command["UID STORE ".len()..])
            } else if upper.starts_with("UID EXPUNGE") {
                self.uid_expunge(&tag, &command["UID EXPUNGE".len()..])
            } else if upper.starts_with("APPEND ") {
                self.append(&tag, &command["APPEND ".len()..])
            } else if upper.starts_with("CLOSE") {
                self.selected = None;
                self.write_ok(&tag, "CLOSE completed")
            } else if upper.starts_with("CHECK") {
                self.write_ok(&tag, "CHECK completed")
            } else {
                self.write_bad(&tag, "演示服务器未实现该命令")
            };
            if outcome.is_err() {
                return;
            }
        }
    }

    fn capability(&mut self, tag: &str) -> std::io::Result<()> {
        self.write_line(&format!("* CAPABILITY {CAPABILITY}"))?;
        self.write_ok(tag, "CAPABILITY completed")
    }

    fn list(&mut self, tag: &str) -> std::io::Result<()> {
        let names: Vec<String> = {
            let store = self.store.lock().unwrap();
            store.folders.keys().cloned().collect()
        };
        for name in names {
            self.write_line(&format!("* LIST (\\HasNoChildren) \"/\" \"{name}\""))?;
        }
        self.write_ok(tag, "LIST completed")
    }

    fn select(&mut self, tag: &str, command: &str) -> std::io::Result<()> {
        let rest = command
            .split_once(' ')
            .map(|(_, rest)| rest)
            .unwrap_or_default();
        let Some((name, _)) = parse_astring(rest) else {
            return self.write_bad(tag, "缺少邮箱名");
        };
        let lookup = {
            let store = self.store.lock().unwrap();
            store.folder(&name).map(|folder| {
                let first_unseen = folder
                    .messages
                    .iter()
                    .position(|m| !m.is_seen())
                    .map(|index| index as u32 + 1);
                (
                    folder.messages.len() as u32,
                    folder.unread(),
                    first_unseen,
                    store.next_uid,
                    store.uid_validity,
                )
            })
        };
        let Some((exists, unseen, first_unseen, next_uid, uid_validity)) = lookup else {
            return self.write_no(tag, "没有这个邮箱");
        };
        self.selected = Some(name);
        self.write_line("* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)")?;
        self.write_line(&format!("* {exists} EXISTS"))?;
        self.write_line("* 0 RECENT")?;
        self.write_line(&format!("* OK [UIDVALIDITY {uid_validity}] UIDs valid"))?;
        self.write_line(&format!("* OK [UIDNEXT {next_uid}] Predicted next UID"))?;
        if unseen > 0 {
            if let Some(seq) = first_unseen {
                self.write_line(&format!("* OK [UNSEEN {seq}] First unseen"))?;
            }
        }
        self.write_ok(tag, "[READ-WRITE] SELECT completed")
    }

    fn status(&mut self, tag: &str, command: &str) -> std::io::Result<()> {
        let rest = command
            .split_once(' ')
            .map(|(_, rest)| rest)
            .unwrap_or_default();
        let Some((name, _)) = parse_astring(rest) else {
            return self.write_bad(tag, "缺少邮箱名");
        };
        let lookup = {
            let store = self.store.lock().unwrap();
            store
                .folder(&name)
                .map(|folder| (folder.messages.len() as u32, folder.unread()))
        };
        let Some((messages, unseen)) = lookup else {
            return self.write_no(tag, "没有这个邮箱");
        };
        self.write_line(&format!(
            "* STATUS \"{name}\" (MESSAGES {messages} UNSEEN {unseen})"
        ))?;
        self.write_ok(tag, "STATUS completed")
    }

    fn uid_fetch(&mut self, tag: &str, rest: &str) -> std::io::Result<()> {
        let (set, items) = match rest.split_once(' ') {
            Some((set, items)) => (set.trim(), items.trim()),
            None => (rest.trim(), ""),
        };
        let items_upper = items.to_ascii_uppercase();
        let Some(folder_name) = self.selected.clone() else {
            return self.write_bad(tag, "必须先 SELECT 一个邮箱");
        };

        let mut out: Vec<u8> = Vec::new();
        let found = {
            let store = self.store.lock().unwrap();
            match store.folder(&folder_name) {
                Some(folder) => {
                    let max_uid = store.next_uid.saturating_sub(1);
                    for uid in parse_set(set, max_uid) {
                        let Some(seq) = folder.seq_of_uid(uid) else {
                            continue;
                        };
                        let message = &folder.messages[(seq - 1) as usize];
                        out.extend_from_slice(format!("* {seq} FETCH (").as_bytes());
                        let mut first = true;
                        push_atom(&mut out, &mut first, &format!("UID {}", message.uid));
                        if items_upper.contains("FLAGS") {
                            push_atom(
                                &mut out,
                                &mut first,
                                &format!("FLAGS ({})", message.flags.join(" ")),
                            );
                        }
                        if items_upper.contains("INTERNALDATE") {
                            push_atom(
                                &mut out,
                                &mut first,
                                &format!("INTERNALDATE \"{}\"", message.internal_date),
                            );
                        }
                        if items_upper.contains("RFC822.SIZE") {
                            push_atom(
                                &mut out,
                                &mut first,
                                &format!("RFC822.SIZE {}", message.size),
                            );
                        }
                        let wants_header = items_upper.contains("BODY.PEEK[HEADER]")
                            || items_upper.contains("BODY[HEADER]");
                        let wants_body = items_upper.contains("BODY.PEEK[]")
                            || items_upper.contains("BODY[]")
                            || items_upper.contains("RFC822");
                        if wants_header {
                            let header = message.header_block();
                            push_atom(
                                &mut out,
                                &mut first,
                                &format!("BODY[HEADER] {{{}}}", header.len()),
                            );
                            out.extend_from_slice(b"\r\n");
                            out.extend_from_slice(&header);
                        }
                        if wants_body {
                            push_atom(
                                &mut out,
                                &mut first,
                                &format!("BODY[] {{{}}}", message.raw.len()),
                            );
                            out.extend_from_slice(b"\r\n");
                            out.extend_from_slice(&message.raw);
                        }
                        out.extend_from_slice(b")\r\n");
                    }
                    true
                }
                None => false,
            }
        };
        if !found {
            return self.write_no(tag, "没有这个邮箱");
        }
        if !out.is_empty() {
            self.stream.write_all(&out)?;
            self.stream.flush()?;
        }
        self.write_ok(tag, "UID FETCH completed")
    }

    fn uid_search(&mut self, tag: &str, criteria: &str) -> std::io::Result<()> {
        let Some(folder_name) = self.selected.clone() else {
            return self.write_bad(tag, "必须先 SELECT 一个邮箱");
        };
        let criteria = criteria.trim();
        let upper = criteria.to_ascii_uppercase();
        let search = {
            let store = self.store.lock().unwrap();
            store.folder(&folder_name).map(|folder| {
                if upper.is_empty() || upper == "ALL" {
                    folder.messages.iter().map(|m| m.uid).collect::<Vec<u32>>()
                } else if upper.contains("UNSEEN") {
                    folder
                        .messages
                        .iter()
                        .filter(|m| !m.is_seen())
                        .map(|m| m.uid)
                        .collect()
                } else if let Some(rest) = upper.strip_prefix("SUBJECT") {
                    let needle = rest.trim().trim_matches('"').to_ascii_lowercase();
                    folder
                        .messages
                        .iter()
                        .filter(|m| {
                            let info = parse_headers(&m.raw);
                            info.subject.to_ascii_lowercase().contains(&needle)
                        })
                        .map(|m| m.uid)
                        .collect()
                } else {
                    folder.messages.iter().map(|m| m.uid).collect()
                }
            })
        };
        let Some(uids) = search else {
            return self.write_no(tag, "没有这个邮箱");
        };
        let list = uids
            .iter()
            .map(|uid| uid.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        // 注意：无结果时必须输出 `* SEARCH`（不能带尾随空格），否则解析器会认为响应不完整。
        if list.is_empty() {
            self.write_line("* SEARCH")?;
        } else {
            self.write_line(&format!("* SEARCH {list}"))?;
        }
        self.write_ok(tag, "UID SEARCH completed")
    }

    fn uid_store(&mut self, tag: &str, rest: &str) -> std::io::Result<()> {
        let Some(folder_name) = self.selected.clone() else {
            return self.write_bad(tag, "必须先 SELECT 一个邮箱");
        };
        let mut parts = rest.splitn(3, ' ');
        let set = parts.next().unwrap_or("").trim();
        let op = parts.next().unwrap_or("").trim().to_ascii_uppercase();
        let flags_text = parts.next().unwrap_or("");
        let flags = extract_flags(flags_text);
        if set.is_empty() || flags.is_empty() {
            return self.write_bad(tag, "UID STORE 参数不完整");
        }
        if !matches!(op.as_str(), "+FLAGS" | "-FLAGS" | "FLAGS") {
            return self.write_bad(tag, "不支持的 STORE 操作");
        }

        let responses: Vec<(u32, u32, Vec<String>)> = {
            let mut store = self.store.lock().unwrap();
            let max_uid = store.next_uid.saturating_sub(1);
            let mut responses = Vec::new();
            for uid in parse_set(set, max_uid) {
                let (add, remove): (Vec<String>, Vec<String>) = match op.as_str() {
                    "+FLAGS" => (flags.clone(), Vec::new()),
                    "-FLAGS" => (Vec::new(), flags.clone()),
                    _ => {
                        let existing: Vec<String> = store
                            .folder(&folder_name)
                            .and_then(|f| f.messages.iter().find(|m| m.uid == uid))
                            .map(|m| m.flags.clone())
                            .unwrap_or_default();
                        let remove = existing
                            .into_iter()
                            .filter(|f| !flags.iter().any(|n| n.eq_ignore_ascii_case(f)))
                            .collect();
                        (flags.clone(), remove)
                    }
                };
                if let Some(updated) = store.set_flags(&folder_name, uid, &add, &remove) {
                    let seq = store
                        .folder(&folder_name)
                        .and_then(|f| f.seq_of_uid(uid))
                        .unwrap_or(1);
                    responses.push((seq, uid, updated));
                }
            }
            responses
        };

        for (seq, uid, flags) in responses {
            self.write_line(&format!(
                "* {seq} FETCH (UID {uid} FLAGS ({}))",
                flags.join(" ")
            ))?;
        }
        self.write_ok(tag, "UID STORE completed")
    }

    fn uid_expunge(&mut self, tag: &str, rest: &str) -> std::io::Result<()> {
        let Some(folder_name) = self.selected.clone() else {
            return self.write_bad(tag, "必须先 SELECT 一个邮箱");
        };
        let set = rest.trim();
        let removed = {
            let mut store = self.store.lock().unwrap();
            let max_uid = store.next_uid.saturating_sub(1);
            let uids = if set.is_empty() {
                None
            } else {
                Some(parse_set(set, max_uid))
            };
            store.expunge(&folder_name, uids.as_deref())
        };
        for _ in removed {
            self.write_line("* 1 EXPUNGE")?;
        }
        self.write_ok(tag, "UID EXPUNGE completed")
    }

    fn append(&mut self, tag: &str, rest: &str) -> std::io::Result<()> {
        let Some((mailbox, remainder)) = parse_astring(rest) else {
            return self.write_bad(tag, "APPEND 缺少邮箱名");
        };
        let Some(open_brace) = remainder.rfind('{') else {
            return self.write_bad(tag, "APPEND 缺少字面量长度");
        };
        let size_text = remainder[open_brace + 1..]
            .trim_end_matches('}')
            .trim_end_matches('+')
            .trim();
        let size: usize = match size_text.parse() {
            Ok(size) => size,
            Err(_) => return self.write_bad(tag, "字面量长度不合法"),
        };
        let flags = extract_flags(&remainder[..open_brace]);

        self.write_line("+ Ready for literal data")?;
        let mut data = vec![0u8; size];
        self.stream.read_exact(&mut data)?;
        // 客户端在字面量之后还会补一个 CRLF，把它读掉。
        let _ = self.read_line();
        self.store
            .lock()
            .unwrap()
            .append(&mailbox, data, &flags, None);
        self.write_ok(tag, "APPEND completed")
    }

    fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        trace_line('S', line);
        self.stream.write_all(line.as_bytes())?;
        self.stream.write_all(b"\r\n")?;
        self.stream.flush()
    }

    fn write_ok(&mut self, tag: &str, text: &str) -> std::io::Result<()> {
        self.write_line(&format!("{tag} OK {text}"))
    }

    fn write_no(&mut self, tag: &str, text: &str) -> std::io::Result<()> {
        self.write_line(&format!("{tag} NO {text}"))
    }

    fn write_bad(&mut self, tag: &str, text: &str) -> std::io::Result<()> {
        self.write_line(&format!("{tag} BAD {text}"))
    }

    fn read_line(&mut self) -> std::io::Result<Option<String>> {
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match self.stream.read(&mut byte) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    buf.push(byte[0]);
                    if buf.ends_with(b"\r\n") {
                        break;
                    }
                    if buf.len() > 1024 * 1024 {
                        return Err(std::io::Error::other("命令行过长"));
                    }
                }
                Err(err) => return Err(err),
            }
        }
        Ok(Some(
            String::from_utf8_lossy(&buf)
                .trim_end_matches(['\r', '\n'])
                .to_string(),
        ))
    }
}

fn push_atom(out: &mut Vec<u8>, first: &mut bool, text: &str) {
    if !*first {
        out.push(b' ');
    }
    *first = false;
    out.extend_from_slice(text.as_bytes());
}

fn split_tag(line: &str) -> Option<(&str, &str)> {
    let (tag, rest) = line.split_once(' ')?;
    if tag.is_empty() {
        return None;
    }
    Some((tag, rest.trim_start()))
}

/// 解析邮箱名：引号字符串或原子。
fn parse_astring(input: &str) -> Option<(String, &str)> {
    let input = input.trim_start();
    if let Some(stripped) = input.strip_prefix('"') {
        let mut value = String::new();
        let mut chars = stripped.char_indices();
        while let Some((index, ch)) = chars.next() {
            match ch {
                '\\' => {
                    if let Some((_, escaped)) = chars.next() {
                        value.push(escaped);
                    }
                }
                '"' => return Some((value, &stripped[index + 1..])),
                _ => value.push(ch),
            }
        }
        return None;
    }
    let end = input.find(' ').unwrap_or(input.len());
    let value = input[..end].trim();
    if value.is_empty() {
        None
    } else {
        Some((value.to_string(), &input[end..]))
    }
}

/// 解析 UID/序号集合：`1:5,7,9:*`。
fn parse_set(set: &str, max: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for part in set.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((left, right)) = part.split_once(':') {
            let left = if left == "*" {
                max
            } else {
                left.parse().unwrap_or(0)
            };
            let right = if right == "*" {
                max
            } else {
                right.parse().unwrap_or(0)
            };
            let (low, high) = if left <= right {
                (left, right)
            } else {
                (right, left)
            };
            for uid in low..=high.min(max) {
                out.push(uid);
            }
        } else if part == "*" {
            out.push(max);
        } else if let Ok(uid) = part.parse::<u32>() {
            out.push(uid);
        }
    }
    out
}

/// 从 `(\Seen \Deleted)` 里取出 flags。
fn extract_flags(text: &str) -> Vec<String> {
    let Some(open) = text.find('(') else {
        return Vec::new();
    };
    let Some(close) = text[open..].find(')') else {
        return Vec::new();
    };
    text[open + 1..open + close]
        .split_whitespace()
        .map(|flag| flag.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uid_sets() {
        assert_eq!(parse_set("1:3", 10), vec![1, 2, 3]);
        assert_eq!(parse_set("1:*,9", 5), vec![1, 2, 3, 4, 5, 9]);
        assert_eq!(parse_set("7", 10), vec![7]);
        assert_eq!(parse_set("3:1", 10), vec![1, 2, 3]);
    }

    #[test]
    fn parses_astrings_and_flags() {
        let (name, rest) = parse_astring("\"Sent\" (\\Seen) {12}").unwrap();
        assert_eq!(name, "Sent");
        assert!(rest.contains("{12}"));
        let (atom, _) = parse_astring("INBOX rest").unwrap();
        assert_eq!(atom, "INBOX");
        assert_eq!(
            extract_flags("(\\Seen \\Deleted)"),
            vec!["\\Seen", "\\Deleted"]
        );
        assert!(extract_flags("()").is_empty());
    }

    #[test]
    fn splits_tags() {
        let (tag, rest) = split_tag("a1 SELECT INBOX").unwrap();
        assert_eq!(tag, "a1");
        assert_eq!(rest, "SELECT INBOX");
        assert!(split_tag("").is_none());
    }
}
