//! 演示邮箱的种子数据：一批中文邮件，覆盖纯文本、HTML、附件、已读/未读等情况。

use chrono::{Duration, Local};

use crate::demo::store::Store;
use crate::mime::{build_message, encode_header_value, format_address, BuildParams};
use crate::model::{Address, OutgoingAttachment};

struct Seed {
    from_name: &'static str,
    from_addr: &'static str,
    subject: &'static str,
    body: &'static str,
    hours_ago: i64,
    seen: bool,
    attachment: Option<(&'static str, &'static str)>,
}

const SEEDS: &[Seed] = &[
    Seed {
        from_name: "RustMail 团队",
        from_addr: "hello@rustmail.dev",
        subject: "欢迎使用 RustMail",
        body: "你好！\n\n这是一封完全由 Rust 驱动的邮件客户端发来的演示邮件。\n\n你现在看到的内容来自内置的本地演示服务器，它实现了 IMAP 与 SMTP 协议的子集，因此收发链路与真实邮箱完全一致。\n\n可以从这些操作开始：\n1. 点击左侧文件夹切换邮箱；\n2. 单击列表中的邮件阅读正文；\n3. 点击「写邮件」给自己发一封，注意「已发送」里的变化；\n4. 右键或按钮标记已读、删除。\n\n—— RustMail 团队",
        hours_ago: 1,
        seen: false,
        attachment: None,
    },
    Seed {
        from_name: "李明",
        from_addr: "liming@example.com",
        subject: "本周项目进度同步",
        body: "大家好，\n\n本周进度如下：\n- 收信链路（IMAP）已完成，支持隐式 TLS / STARTTLS / 明文；\n- 发信链路（SMTP）自实现完成，支持 AUTH PLAIN 与 AUTH LOGIN；\n- 桌面界面完成第一阶段，包含文件夹、列表、阅读与写邮件；\n- 待办：附件保存、草稿自动保存、更多搜索条件。\n\n下周例会时间不变，请提前准备 demo。\n\n李明",
        hours_ago: 3,
        seen: false,
        attachment: None,
    },
    Seed {
        from_name: "王芳",
        from_addr: "wangfang@corp.example.com",
        subject: "会议纪要：邮件客户端第一期评审",
        body: "各位好，\n\n第一期评审纪要见附件，请相关同事在周五前确认。\n\n要点：\n1. 界面统一使用中文，字体回退需要覆盖 CJK；\n2. 不引入 WebView，HTML 邮件转纯文本展示，避免脚本风险；\n3. 密码使用 Windows DPAPI 保管，不落明文；\n4. 演示模式必须可离线运行。\n\n王芳",
        hours_ago: 20,
        seen: true,
        attachment: Some(("会议纪要.txt", "第一期评审纪要\n\n1. 界面中文化\n2. 不引入 WebView\n3. DPAPI 保管密码\n4. 离线演示模式\n")),
    },
    Seed {
        from_name: "运维平台",
        from_addr: "no-reply@ops.example.com",
        subject: "【通知】周六 02:00-04:00 系统维护",
        body: "<html><body><h2>系统维护通知</h2><p>维护窗口：<b>周六 02:00 - 04:00</b></p><p>影响范围：邮件网关、对象存储。</p><p>如遇问题请联系 <a href=\"mailto:ops@example.com\">ops@example.com</a>，更多信息见 <a href=\"https://status.example.com\">状态页</a>。</p></body></html>",
        hours_ago: 26,
        seen: false,
        attachment: None,
    },
    Seed {
        from_name: "张伟",
        from_addr: "zhangwei@corp.example.com",
        subject: "周报：第 49 周",
        body: "本周完成：\n- 完成 IMAP 拉取与缓存；\n- 完成 MIME 构建与解析；\n- 与产品对齐了演示脚本。\n\n下周计划：\n- 附件收发的完整链路；\n- 搜索与筛选优化。",
        hours_ago: 30,
        seen: true,
        attachment: None,
    },
    Seed {
        from_name: "Anna Chen",
        from_addr: "anna.chen@example.com",
        subject: "Hello from sunny Shanghai",
        body: "Hi there,\n\nJust a quick note to say the new mail client looks great. The Chinese rendering is perfect and the layout feels clean.\n\nLet me know when we can schedule a demo.\n\nBest,\nAnna",
        hours_ago: 44,
        seen: true,
        attachment: None,
    },
    Seed {
        from_name: "财务中心",
        from_addr: "finance@corp.example.com",
        subject: "11 月发票已开具",
        body: "您好，\n\n11 月服务费发票已开具，详见附件。\n\n如有疑问请回复本邮件。\n\n财务中心",
        hours_ago: 50,
        seen: false,
        attachment: Some(("发票-2026-11.txt", "（演示用占位发票）\n金额：￥12,800.00\n状态：已开具\n")),
    },
    Seed {
        from_name: "GitHub",
        from_addr: "notifications@github.com",
        subject: "[rustmail] 3 个新的 pull request",
        body: "You have 3 pull requests waiting for review:\n\n- feat: attach files to compose\n- fix: handle non-UTF8 headers\n- docs: add MCP usage\n\nView them on GitHub.",
        hours_ago: 60,
        seen: true,
        attachment: None,
    },
    Seed {
        from_name: "行政部",
        from_addr: "admin@corp.example.com",
        subject: "本周五团队午餐安排",
        body: "各位同事：\n\n本周五 12:00 在 3 楼餐厅安排团队午餐，预计 24 人参加。\n\n有饮食禁忌的同事请在本周三前回复本邮件。\n\n行政部",
        hours_ago: 72,
        seen: true,
        attachment: None,
    },
    Seed {
        from_name: "性能测试",
        from_addr: "perf@example.com",
        subject: "性能测试报告：1000 封邮件列表加载",
        body: "测试结论：\n\n1. 打开文件夹时仅拉取头部（BODY[HEADER]），1000 封邮件平均耗时 1.2s；\n2. 打开单封邮件正文（BODY[]）平均 40ms；\n3. 本地缓存命中时列表渲染 <16ms；\n4. 内存占用稳定在 90MB 左右。\n\n整体满足桌面客户端的交互要求。",
        hours_ago: 90,
        seen: false,
        attachment: None,
    },
    Seed {
        from_name: "陈晓",
        from_addr: "chenxiao@corp.example.com",
        subject: "回复：关于 IMAP 同步策略",
        body: "同意定时轮询的方案，先不实现 IDLE。\n\n建议默认 60 秒一次 NOOP + 状态检查，用户可以在设置里调整；断线后指数退避重连，避免把服务器打爆。",
        hours_ago: 100,
        seen: true,
        attachment: None,
    },
    Seed {
        from_name: "监控告警",
        from_addr: "alert@ops.example.com",
        subject: "【告警已恢复】storage-02 磁盘使用率 85%",
        body: "告警对象：storage-02\n指标：磁盘使用率\n当前值：52.1%\n状态：已恢复\n\n本邮件由监控平台自动发送。",
        hours_ago: 120,
        seen: true,
        attachment: None,
    },
];

/// 构造种子邮箱。
pub fn seeded_store() -> Store {
    let mut store = Store::empty();
    let now = Local::now().fixed_offset();

    for seed in SEEDS {
        let from = Address::new(Some(seed.from_name.to_string()), seed.from_addr);
        let to = vec![Address::new(
            Some("演示用户".to_string()),
            "demo@rustmail.local",
        )];
        let raw = if seed.body.trim_start().starts_with('<') {
            html_message(
                &from,
                &to,
                seed.subject,
                seed.body,
                now - Duration::hours(seed.hours_ago),
            )
        } else {
            let attachments: Vec<OutgoingAttachment> = seed
                .attachment
                .map(|(name, content)| OutgoingAttachment {
                    file_name: name.to_string(),
                    data: content.as_bytes().to_vec(),
                })
                .into_iter()
                .collect();
            let mut params = BuildParams::new(&from, &to, seed.subject, seed.body);
            params.date = Some(now - Duration::hours(seed.hours_ago));
            params.attachments = &attachments;
            build_message(&params)
        };
        let flags = if seed.seen {
            vec!["\\Seen".to_string()]
        } else {
            Vec::new()
        };
        store.append(
            "INBOX",
            raw,
            &flags,
            Some(now - Duration::hours(seed.hours_ago)),
        );
    }

    // 已发送
    let sent_from = Address::new(Some("演示用户".to_string()), "demo@rustmail.local");
    let sent_to = vec![Address::new(
        Some("客户 王先生".to_string()),
        "wang@client.example.com",
    )];
    let raw = {
        let mut params = BuildParams::new(
            &sent_from,
            &sent_to,
            "报价单已发送，请查收",
            "王先生您好，\n\n报价单与合同附件已通过邮件发送，如有疑问随时联系。\n\n演示用户",
        );
        params.date = Some(now - Duration::hours(8));
        build_message(&params)
    };
    store.append(
        "Sent",
        raw,
        &["\\Seen".to_string()],
        Some(now - Duration::hours(8)),
    );

    let team = vec![Address::new(
        Some("团队".to_string()),
        "team@corp.example.com",
    )];
    let raw = {
        let mut params = BuildParams::new(
            &sent_from,
            &team,
            "演示环境已就绪",
            "各位好，\n\n演示环境已经搭建完成，可以直接试用。\n\n演示用户",
        );
        params.date = Some(now - Duration::hours(28));
        build_message(&params)
    };
    store.append(
        "Sent",
        raw,
        &["\\Seen".to_string()],
        Some(now - Duration::hours(28)),
    );

    // 草稿
    let draft_to = vec![Address::address_only("todo@example.com")];
    let raw = {
        let mut params = BuildParams::new(
            &sent_from,
            &draft_to,
            "（草稿）下季度计划",
            "写了一半的草稿内容……",
        );
        params.date = Some(now - Duration::hours(2));
        build_message(&params)
    };
    store.append(
        "Drafts",
        raw,
        &["\\Draft".to_string()],
        Some(now - Duration::hours(2)),
    );

    // 归档
    let archive_from = Address::new(Some("旧项目".to_string()), "archive@example.com");
    let demo_user = vec![Address::new(
        Some("演示用户".to_string()),
        "demo@rustmail.local",
    )];
    let raw = {
        let mut params = BuildParams::new(
            &archive_from,
            &demo_user,
            "2025 年项目资料归档",
            "旧项目资料已归档，仅作留存。",
        );
        params.date = Some(now - Duration::days(200));
        build_message(&params)
    };
    store.append(
        "Archive",
        raw,
        &["\\Seen".to_string()],
        Some(now - Duration::days(200)),
    );

    // 回收站里放一封
    let spam_from = Address::new(Some("广告".to_string()), "spam@example.com");
    let raw = {
        let mut params = BuildParams::new(
            &spam_from,
            &demo_user,
            "限时优惠，仅限今日",
            "这是一封无用的推广邮件。",
        );
        params.date = Some(now - Duration::days(3));
        build_message(&params)
    };
    store.append(
        "Trash",
        raw,
        &["\\Seen".to_string(), "\\Deleted".to_string()],
        Some(now - Duration::days(3)),
    );

    store
}

fn html_message(
    from: &Address,
    to: &[Address],
    subject: &str,
    html: &str,
    date: chrono::DateTime<chrono::FixedOffset>,
) -> Vec<u8> {
    let message_id = format!("<{}@demo.rustmail.local>", uuid::Uuid::new_v4());
    format!(
        "Date: {}\r\n\
         From: {}\r\n\
         To: {}\r\n\
         Subject: {}\r\n\
         Message-ID: {}\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Transfer-Encoding: 8bit\r\n\
         X-Mailer: RustMail\r\n\
         \r\n{}",
        date.to_rfc2822(),
        format_address(from),
        to.iter().map(format_address).collect::<Vec<_>>().join(", "),
        encode_header_value(subject),
        message_id,
        html
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::parse::parse_message;

    #[test]
    fn seeds_inbox_and_other_folders() {
        let store = seeded_store();
        assert!(store.messages("INBOX").len() >= 12);
        assert!(!store.messages("Sent").is_empty());
        assert!(!store.messages("Drafts").is_empty());
        assert!(!store.messages("Archive").is_empty());
        assert!(!store.messages("Trash").is_empty());
        let unread = store.folders["INBOX"].unread();
        assert!(unread > 0 && unread < store.messages("INBOX").len() as u32);
    }

    #[test]
    fn seeded_messages_parse_cleanly() {
        let store = seeded_store();
        for message in store.messages("INBOX") {
            let parsed = parse_message(&message.raw);
            assert!(!parsed.subject.is_empty(), "空主题的种子邮件");
            assert!(!parsed.from.is_empty(), "缺少发件人");
            assert!(!parsed.text.trim().is_empty(), "正文为空");
        }
    }

    #[test]
    fn seed_contains_html_and_attachment_mails() {
        let store = seeded_store();
        let mut has_html = false;
        let mut has_attachment = false;
        for message in store.messages("INBOX") {
            let parsed = parse_message(&message.raw);
            has_html |= parsed.html.is_some();
            has_attachment |= !parsed.attachments.is_empty();
        }
        assert!(has_html);
        assert!(has_attachment);
    }
}
