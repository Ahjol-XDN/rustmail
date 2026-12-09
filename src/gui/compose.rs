//! 写邮件视图（内嵌在主窗口右侧/中部，不使用浮动窗口——与 eframe 0.38 的 ui 模型保持兼容）。

use crate::mail::parse::ParsedMessage;
use crate::model::{join_addresses, Address, ComposeMessage};

/// 写邮件视图产生的动作。
pub enum ComposeAction {
    None,
    Send,
    SaveDraft,
    Close,
    AddAttachment,
}

/// 写邮件视图状态。
#[derive(Clone)]
pub struct ComposeState {
    pub to: String,
    pub cc: String,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<String>,
    pub show_cc: bool,
    pub sending: bool,
    pub error: Option<String>,
}

impl ComposeState {
    pub fn blank() -> Self {
        Self {
            to: String::new(),
            cc: String::new(),
            subject: String::new(),
            body: String::new(),
            attachments: Vec::new(),
            show_cc: false,
            sending: false,
            error: None,
        }
    }

    pub fn reply(message: &ParsedMessage) -> Self {
        let subject = if message.subject.to_ascii_lowercase().starts_with("re:") {
            message.subject.clone()
        } else {
            format!("Re: {}", message.subject)
        };
        let to = message
            .from
            .first()
            .map(|a: &Address| a.display())
            .unwrap_or_default();
        let quoted = format!(
            "\n\n--- 原始邮件 ---\n发件人：{}\n时间：{}\n\n{}",
            join_addresses(&message.from),
            message.date.clone().unwrap_or_default(),
            message.text
        );
        Self {
            to,
            subject,
            body: quoted,
            ..Self::blank()
        }
    }

    pub fn forward(message: &ParsedMessage) -> Self {
        let subject = if message.subject.to_ascii_lowercase().starts_with("fwd:")
            || message.subject.to_ascii_lowercase().starts_with("fw:")
        {
            message.subject.clone()
        } else {
            format!("Fwd: {}", message.subject)
        };
        let body = format!(
            "\n\n---------- 转发的邮件 ----------\n发件人：{}\n收件人：{}\n时间：{}\n主题：{}\n\n{}",
            join_addresses(&message.from),
            join_addresses(&message.to),
            message.date.clone().unwrap_or_default(),
            message.subject,
            message.text
        );
        Self {
            subject,
            body,
            ..Self::blank()
        }
    }

    pub fn from_draft(draft: &ComposeMessage) -> Self {
        Self {
            to: draft.to.clone(),
            cc: draft.cc.clone(),
            subject: draft.subject.clone(),
            body: draft.body.clone(),
            attachments: draft.attachments.clone(),
            show_cc: !draft.cc.trim().is_empty(),
            ..Self::blank()
        }
    }

    pub fn to_message(&self) -> ComposeMessage {
        ComposeMessage {
            to: self.to.clone(),
            cc: self.cc.clone(),
            subject: self.subject.clone(),
            body: self.body.clone(),
            attachments: self.attachments.clone(),
        }
    }

    pub fn add_attachment(&mut self, path: String) {
        if !self.attachments.contains(&path) {
            self.attachments.push(path);
        }
    }

    /// 在给定的 `ui` 里绘制整个写信界面。
    pub fn ui_inline(&mut self, ui: &mut egui::Ui) -> ComposeAction {
        let mut action = ComposeAction::None;

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("写邮件").size(17.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.sending {
                    ui.spinner();
                    ui.label("正在发送…");
                } else {
                    if ui
                        .add(egui::Button::new("发送").fill(crate::gui::theme::ACCENT))
                        .clicked()
                    {
                        action = ComposeAction::Send;
                    }
                    if ui.button("存草稿").clicked() {
                        action = ComposeAction::SaveDraft;
                    }
                    if ui.button("添加附件").clicked() {
                        action = ComposeAction::AddAttachment;
                    }
                    if ui.button("放弃").clicked() {
                        action = ComposeAction::Close;
                    }
                }
            });
        });
        ui.separator();

        ui.horizontal(|ui| {
            ui.label("收件人：");
            let width = (ui.available_width() - 8.0).max(120.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.to)
                    .hint_text("多个地址用逗号分隔，如：张三 <a@b.com>, c@d.com")
                    .desired_width(width),
            );
        });
        ui.horizontal(|ui| {
            if self.show_cc {
                ui.label("抄送：");
                let width = (ui.available_width() - 8.0).max(120.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.cc)
                        .hint_text("可选")
                        .desired_width(width),
                );
            } else if ui.button("＋ 添加抄送").clicked() {
                self.show_cc = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("主题：");
            let width = (ui.available_width() - 8.0).max(120.0);
            ui.add(egui::TextEdit::singleline(&mut self.subject).desired_width(width));
        });

        if !self.attachments.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("附件：");
                let mut remove: Option<usize> = None;
                for (index, path) in self.attachments.iter().enumerate() {
                    let name = std::path::Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(path)
                        .to_string();
                    if ui
                        .button(format!("{}  ✕", truncate(&name, 24)))
                        .on_hover_text(path)
                        .clicked()
                    {
                        remove = Some(index);
                    }
                }
                if let Some(index) = remove {
                    self.attachments.remove(index);
                }
            });
        }

        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let height = (ui.available_height() - 8.0).max(200.0);
                ui.add_sized(
                    [ui.available_width(), height],
                    egui::TextEdit::multiline(&mut self.body).hint_text("正文…"),
                );
            });

        if let Some(error) = &self.error {
            ui.colored_label(egui::Color32::from_rgb(0xD9, 0x3B, 0x3B), error);
        }
        action
    }
}

pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed() -> ParsedMessage {
        ParsedMessage {
            subject: "项目进度".into(),
            from: vec![Address::new(Some("李明".into()), "liming@example.com")],
            to: vec![Address::address_only("me@example.com")],
            text: "本周进度如下".into(),
            ..Default::default()
        }
    }

    #[test]
    fn reply_prefills_recipient_and_quote() {
        let compose = ComposeState::reply(&parsed());
        assert!(compose.to.contains("liming@example.com"));
        assert_eq!(compose.subject, "Re: 项目进度");
        assert!(compose.body.contains("本周进度如下"));
        let again = ComposeState::reply(&ParsedMessage {
            subject: "Re: 项目进度".into(),
            ..parsed()
        });
        assert_eq!(again.subject, "Re: 项目进度");
    }

    #[test]
    fn forward_prefixes_subject() {
        let compose = ComposeState::forward(&parsed());
        assert_eq!(compose.subject, "Fwd: 项目进度");
        assert!(compose.body.contains("转发的邮件"));
    }

    #[test]
    fn truncate_keeps_char_boundaries() {
        assert_eq!(truncate("短", 5), "短");
        let long = truncate("这是一个很长的中文标题内容", 6);
        assert_eq!(long.chars().count(), 6);
        assert!(long.ends_with('…'));
    }
}
