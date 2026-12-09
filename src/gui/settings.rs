//! 设置视图：账户增删改、连接测试、主题切换（内嵌面板）。

use std::sync::mpsc::{self, Receiver};

use crate::config::{Account, Config, ProviderPreset, ServerConfig, TlsMode};

/// 设置视图产生的动作。
pub enum SettingsAction {
    None,
    Save(Box<Account>, Option<String>),
    Delete(String),
    Close,
}

/// 设置视图状态。
pub struct SettingsState {
    pub editing: String,
    pub name: String,
    pub email: String,
    pub display_name: String,
    pub sent_folder: String,
    pub refresh_secs: String,
    pub imap_host: String,
    pub imap_port: String,
    pub imap_tls: TlsMode,
    pub imap_user: String,
    pub smtp_host: String,
    pub smtp_port: String,
    pub smtp_tls: TlsMode,
    pub smtp_user: String,
    pub insecure: bool,
    pub password: String,
    pub message: Option<String>,
    /// `message` 是否是错误（错误用红字显示）。
    pub message_is_error: bool,
    test_rx: Option<Receiver<Result<String, String>>>,
    pub test_result: Option<Result<String, String>>,
    pub config_path: String,
    pub dark: bool,
}

impl SettingsState {
    pub fn new(config: &Config, dark: bool, config_path: &std::path::Path) -> Self {
        let mut state = Self {
            editing: String::new(),
            name: String::new(),
            email: String::new(),
            display_name: String::new(),
            sent_folder: "Sent".to_string(),
            refresh_secs: "60".to_string(),
            imap_host: String::new(),
            imap_port: "993".to_string(),
            imap_tls: TlsMode::Implicit,
            imap_user: String::new(),
            smtp_host: String::new(),
            smtp_port: "465".to_string(),
            smtp_tls: TlsMode::Implicit,
            smtp_user: String::new(),
            insecure: false,
            password: String::new(),
            message: None,
            message_is_error: false,
            test_rx: None,
            test_result: None,
            config_path: config_path.display().to_string(),
            dark,
        };
        if let Some(account) = config.accounts.first() {
            state.load_account(account);
        } else {
            state.message = Some("填写账户信息后保存，即可开始收发邮件".to_string());
        }
        state
    }

    pub fn load_account(&mut self, account: &Account) {
        self.editing = account.name.clone();
        self.name = account.name.clone();
        self.email = account.email.clone();
        self.display_name = account.display_name.clone();
        self.sent_folder = account.sent_folder.clone();
        self.refresh_secs = account.refresh_secs.to_string();
        self.imap_host = account.imap.host.clone();
        self.imap_port = account.imap.port.to_string();
        self.imap_tls = account.imap.tls;
        self.imap_user = account.imap.username.clone();
        self.smtp_host = account.smtp.host.clone();
        self.smtp_port = account.smtp.port.to_string();
        self.smtp_tls = account.smtp.tls;
        self.smtp_user = account.smtp.username.clone();
        self.insecure = account.imap.insecure || account.smtp.insecure;
        self.password.clear();
        self.test_result = None;
        self.message = None;
        self.message_is_error = false;
    }

    /// 当前填写的邮箱地址能匹配到哪个服务商预设（自定义域名返回 `None`）。
    pub fn matched_preset(&self) -> Option<&'static ProviderPreset> {
        ProviderPreset::find_by_email(&self.email)
    }

    /// 一键填入服务商的服务器、端口、加密方式与「已发送」文件夹名。
    pub fn apply_preset(&mut self, preset: &'static ProviderPreset) {
        self.imap_host = preset.imap_host.to_string();
        self.imap_port = preset.imap_port.to_string();
        self.imap_tls = preset.imap_tls;
        self.smtp_host = preset.smtp_host.to_string();
        self.smtp_port = preset.smtp_port.to_string();
        self.smtp_tls = preset.smtp_tls;
        self.sent_folder = preset.sent_folder.to_string();
        if self.name.trim().is_empty() {
            self.name = preset.id.to_string();
        }
        self.test_result = None;
        self.message = None;
    }

    /// 填完邮箱地址后，如果服务器还是空的，就按域名自动补齐。
    pub fn autofill_from_email(&mut self) {
        if !self.imap_host.trim().is_empty() || !self.smtp_host.trim().is_empty() {
            return;
        }
        if let Some(preset) = self.matched_preset() {
            self.apply_preset(preset);
        }
    }

    pub fn clear_form(&mut self) {
        let config_path = self.config_path.clone();
        let dark = self.dark;
        *self = Self {
            editing: String::new(),
            name: String::new(),
            email: String::new(),
            display_name: String::new(),
            sent_folder: "Sent".to_string(),
            refresh_secs: "60".to_string(),
            imap_host: String::new(),
            imap_port: "993".to_string(),
            imap_tls: TlsMode::Implicit,
            imap_user: String::new(),
            smtp_host: String::new(),
            smtp_port: "465".to_string(),
            smtp_tls: TlsMode::Implicit,
            smtp_user: String::new(),
            insecure: false,
            password: String::new(),
            message: Some("填写新账户信息后保存".to_string()),
            message_is_error: false,
            test_rx: None,
            test_result: None,
            config_path,
            dark,
        };
    }

    pub fn build_account(&self) -> Result<Account, String> {
        let imap_port: u16 = self
            .imap_port
            .trim()
            .parse()
            .map_err(|_| "IMAP 端口必须是数字".to_string())?;
        let smtp_port: u16 = self
            .smtp_port
            .trim()
            .parse()
            .map_err(|_| "SMTP 端口必须是数字".to_string())?;
        let refresh_secs: u64 = self
            .refresh_secs
            .trim()
            .parse()
            .map_err(|_| "刷新间隔必须是数字（秒）".to_string())?;
        let account = Account {
            name: self.name.trim().to_string(),
            email: self.email.trim().to_string(),
            display_name: self.display_name.trim().to_string(),
            sent_folder: if self.sent_folder.trim().is_empty() {
                "Sent".to_string()
            } else {
                self.sent_folder.trim().to_string()
            },
            refresh_secs: refresh_secs.max(10),
            imap: ServerConfig {
                host: self.imap_host.trim().to_string(),
                port: imap_port,
                tls: self.imap_tls,
                username: self.imap_user.trim().to_string(),
                insecure: self.insecure,
            },
            smtp: ServerConfig {
                host: self.smtp_host.trim().to_string(),
                port: smtp_port,
                tls: self.smtp_tls,
                username: self.smtp_user.trim().to_string(),
                insecure: self.insecure,
            },
        };
        account.validate().map_err(|e| format!("{e:#}"))?;
        Ok(account)
    }

    /// 在后台线程里测试 IMAP + SMTP 连接。
    pub fn start_test(&mut self) {
        let account = match self.build_account() {
            Ok(account) => account,
            Err(err) => {
                self.message = None;
                self.test_result = Some(Err(err));
                return;
            }
        };
        if self.password.trim().is_empty() {
            self.message = None;
            let hint = self
                .matched_preset()
                .map(|preset| format!("（{}：{}）", preset.label, preset.credential_hint))
                .unwrap_or_default();
            self.test_result = Some(Err(format!("请先填写密码 / 授权码{hint}")));
            return;
        }
        self.message = None;
        let password = self.password.clone();
        let (tx, rx) = mpsc::channel();
        self.test_rx = Some(rx);
        self.test_result = None;
        std::thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let mut conn =
                    crate::mail::imap_client::ImapConnection::connect(&account, &password)
                        .map_err(|e| format!("IMAP：{e:#}"))?;
                let folders = conn.list_folders().map_err(|e| format!("IMAP：{e:#}"))?;
                conn.logout();
                let username = account.smtp.effective_username(&account.email);
                crate::mail::smtp::SmtpClient::connect(&account.smtp, &username, &password)
                    .map_err(|e| format!("SMTP：{e:#}"))?;
                Ok(format!(
                    "连接成功：IMAP 共 {} 个文件夹，SMTP 可用",
                    folders.len()
                ))
            })();
            let _ = tx.send(result);
        });
    }

    fn poll_test(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.test_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.test_result = Some(result);
                    self.test_rx = None;
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.test_rx = None;
                    self.test_result = Some(Err("连接测试线程意外退出".to_string()));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn ui_inline(&mut self, ui: &mut egui::Ui, accounts: &[Account]) -> SettingsAction {
        self.poll_test(ui.ctx());
        let mut action = SettingsAction::None;

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("设置").size(17.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("返回").clicked() {
                    action = SettingsAction::Close;
                }
            });
        });
        ui.separator();

        ui.horizontal_top(|ui| {
            let list_height = ui.available_height();
            ui.allocate_ui_with_layout(
                egui::vec2(210.0, list_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.label(egui::RichText::new("账户").strong());
                    for account in accounts {
                        let selected = self.editing == account.name;
                        let label = format!("{} · {}", account.name, account.email);
                        if ui.selectable_label(selected, label).clicked() {
                            self.load_account(account);
                        }
                    }
                    ui.add_space(6.0);
                    if ui.button("＋ 新建账户").clicked() {
                        self.clear_form();
                    }
                    ui.add_space(10.0);
                    ui.separator();
                    ui.label(egui::RichText::new("界面").strong());
                    let mut dark = self.dark;
                    if ui.checkbox(&mut dark, "暗色主题").changed() {
                        self.dark = dark;
                    }
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("配置保存于").small());
                    ui.label(egui::RichText::new(&self.config_path).small());
                },
            );

            ui.separator();

            let form_width = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(form_width, list_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            self.form_ui(ui, &mut action);
                        });
                },
            );
        });
        action
    }

    /// 右侧表单（用手工行代替 Grid，避免额外布局 pass）。
    fn form_ui(&mut self, ui: &mut egui::Ui, action: &mut SettingsAction) {
        ui.heading(if self.editing.is_empty() {
            "新建账户".to_string()
        } else {
            format!("编辑账户：{}", self.editing)
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("常用邮箱：").strong());
            for preset in crate::config::PROVIDERS {
                if ui.button(preset.label).clicked() {
                    self.apply_preset(preset);
                }
            }
        });
        if let Some(preset) = self.matched_preset() {
            ui.label(
                egui::RichText::new(format!("{}：{}", preset.label, preset.credential_hint))
                    .small()
                    .weak(),
            );
        } else {
            ui.label(
                egui::RichText::new("点一下服务商名自动填好服务器与端口；自定义域名请手动填写")
                    .small()
                    .weak(),
            );
        }
        ui.add_space(6.0);

        field(ui, "账户名", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .hint_text("用于 CLI/MCP 指定，如 work")
                    .desired_width(300.0),
            );
        });
        let mut email_changed = false;
        field(ui, "邮箱地址", |ui| {
            let response = ui.add(egui::TextEdit::singleline(&mut self.email).desired_width(300.0));
            email_changed = response.changed();
        });
        if email_changed {
            self.autofill_from_email();
        }
        field(ui, "显示名", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.display_name).desired_width(300.0));
        });
        field(ui, "IMAP 服务器", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.imap_host)
                    .hint_text("imap.example.com")
                    .desired_width(300.0),
            );
        });
        field(ui, "IMAP 端口", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.imap_port).desired_width(80.0));
        });
        field(ui, "IMAP 加密", |ui| {
            tls_combo(ui, "imap-tls", &mut self.imap_tls);
        });
        field(ui, "IMAP 用户名", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.imap_user)
                    .hint_text("留空则使用邮箱地址")
                    .desired_width(300.0),
            );
        });
        field(ui, "SMTP 服务器", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.smtp_host)
                    .hint_text("smtp.example.com")
                    .desired_width(300.0),
            );
        });
        field(ui, "SMTP 端口", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.smtp_port).desired_width(80.0));
        });
        field(ui, "SMTP 加密", |ui| {
            tls_combo(ui, "smtp-tls", &mut self.smtp_tls);
        });
        field(ui, "SMTP 用户名", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.smtp_user)
                    .hint_text("留空则使用邮箱地址")
                    .desired_width(300.0),
            );
        });
        field(ui, "已发送文件夹", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.sent_folder).desired_width(160.0));
        });
        field(ui, "刷新间隔（秒）", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.refresh_secs).desired_width(80.0));
        });
        field(ui, "密码 / 授权码", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.password)
                    .password(true)
                    .hint_text(if self.editing.is_empty() {
                        "必填"
                    } else {
                        "留空表示不修改已保存的密码"
                    })
                    .desired_width(300.0),
            );
        });
        ui.horizontal(|ui| {
            ui.add_sized([104.0, 20.0], egui::Label::new("证书校验"));
            ui.checkbox(&mut self.insecure, "允许自签证书（不安全）");
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new("保存").fill(crate::gui::theme::ACCENT))
                .clicked()
            {
                match self.build_account() {
                    Ok(account) => {
                        let password = if self.password.trim().is_empty() {
                            None
                        } else {
                            Some(self.password.clone())
                        };
                        *action = SettingsAction::Save(Box::new(account), password);
                    }
                    Err(err) => {
                        self.test_result = None;
                        self.message_is_error = true;
                        self.message = Some(err);
                    }
                }
            }
            if ui.button("测试连接").clicked() {
                self.start_test();
            }
            if !self.editing.is_empty() && ui.button("删除账户").clicked() {
                *action = SettingsAction::Delete(self.editing.clone());
            }
        });

        if self.test_rx.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("正在测试连接…");
            });
        }
        if let Some(result) = &self.test_result {
            match result {
                Ok(text) => ui.colored_label(egui::Color32::from_rgb(0x2E, 0x9E, 0x5B), text),
                Err(text) => ui.colored_label(egui::Color32::from_rgb(0xD9, 0x3B, 0x3B), text),
            };
        } else if let Some(message) = &self.message {
            ui.add_space(4.0);
            if self.message_is_error {
                ui.colored_label(egui::Color32::from_rgb(0xD9, 0x3B, 0x3B), message);
            } else {
                ui.label(message);
            }
        }
    }
}

/// 一行表单项：左侧固定宽度标签（右对齐），右侧自定义控件。
fn field(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(110.0, 22.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(label);
            },
        );
        add(ui);
    });
}

fn tls_combo(ui: &mut egui::Ui, id: &str, tls: &mut TlsMode) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(tls.label())
        .width(170.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(tls, TlsMode::Implicit, "隐式 TLS（993/465）");
            ui.selectable_value(tls, TlsMode::Starttls, "STARTTLS（143/587）");
            ui.selectable_value(tls, TlsMode::None, "明文（不加密）");
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> SettingsState {
        let mut state = SettingsState::new(
            &Config::default(),
            true,
            std::path::Path::new("C:/tmp/config.toml"),
        );
        state.name = "work".into();
        state.email = "me@example.com".into();
        state.imap_host = "imap.example.com".into();
        state.smtp_host = "smtp.example.com".into();
        state
    }

    #[test]
    fn builds_account_from_form() {
        let state = state();
        let account = state.build_account().unwrap();
        assert_eq!(account.name, "work");
        assert_eq!(account.imap.port, 993);
        assert_eq!(account.smtp.port, 465);
        assert_eq!(account.refresh_secs, 60);
    }

    #[test]
    fn rejects_bad_numbers() {
        let mut state = state();
        state.imap_port = "abc".into();
        assert!(state.build_account().is_err());
        state.imap_port = "993".into();
        state.refresh_secs = "x".into();
        assert!(state.build_account().is_err());
    }

    #[test]
    fn load_account_populates_fields() {
        let mut state = state();
        let account = state.build_account().unwrap();
        state.load_account(&account);
        assert_eq!(state.editing, "work");
        assert_eq!(state.imap_tls, TlsMode::Implicit);
        assert!(state.password.is_empty());
    }

    #[test]
    fn preset_fills_servers_and_sent_folder() {
        let mut state = state();
        let preset = ProviderPreset::find_by_id("qq").expect("qq preset");
        state.apply_preset(preset);
        assert_eq!(state.imap_host, "imap.qq.com");
        assert_eq!(state.imap_port, "993");
        assert_eq!(state.imap_tls, TlsMode::Implicit);
        assert_eq!(state.smtp_host, "smtp.qq.com");
        assert_eq!(state.smtp_port, "465");
        assert_eq!(state.smtp_tls, TlsMode::Implicit);
        assert_eq!(state.sent_folder, "Sent Messages");
    }

    #[test]
    fn autofill_only_when_servers_empty() {
        let mut state = SettingsState::new(
            &Config::default(),
            true,
            std::path::Path::new("C:/tmp/config.toml"),
        );
        state.email = "me@163.com".into();
        state.autofill_from_email();
        assert_eq!(state.imap_host, "imap.163.com");
        assert_eq!(state.smtp_host, "smtp.163.com");

        state.email = "me@qq.com".into();
        state.autofill_from_email();
        assert_eq!(state.imap_host, "imap.163.com", "已有服务器时不应被覆盖");
    }

    #[test]
    fn test_connection_requires_password() {
        let mut state = state();
        state.start_test();
        let result = state.test_result.as_ref().expect("应该有测试结果");
        let err = result.as_ref().expect_err("空密码应报错");
        assert!(err.contains("密码"), "{err}");
    }
}
