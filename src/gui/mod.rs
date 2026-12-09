//! egui 桌面界面：账户/文件夹侧栏、邮件列表、阅读栏、写信与设置视图。
//!
//! 说明：本版本 eframe 的 `App::ui` 模型下浮动 `egui::Window` 无法稳定绘制，
//! 因此写信与设置都做成内嵌视图（`View`），也更适合键盘操作。

pub mod compose;
pub mod settings;
pub mod theme;

use std::time::Instant;

use egui::{Key, RichText};

use crate::config::Account;
use crate::mail::parse::ParsedMessage;
use crate::model::{Folder, MessageHeader};
use crate::service::MailService;
use crate::worker::{AccountWorker, Event, Job};

use compose::{ComposeAction, ComposeState};
use settings::{SettingsAction, SettingsState};

/// 主区域当前展示的内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Mail,
    Compose,
    Settings,
}

/// 阅读栏上可触发的动作。
enum ReaderAction {
    None,
    MarkSeen(bool),
    Delete,
    Reply,
    Forward,
    SaveAttachment(usize),
    OpenHtml,
}

pub struct MailApp {
    service: MailService,
    worker: Option<AccountWorker>,
    account_index: usize,
    folders: Vec<Folder>,
    current_folder: String,
    messages: Vec<MessageHeader>,
    selected_uid: Option<u32>,
    reader: Option<ParsedMessage>,
    search: String,
    status: String,
    error: Option<String>,
    busy: bool,
    compose: Option<ComposeState>,
    settings: Option<SettingsState>,
    view: View,
    last_refresh: Instant,
    dark: bool,
    demo: bool,
}

impl MailApp {
    pub fn new(cc: &eframe::CreationContext<'_>, service: MailService, demo: bool) -> Self {
        theme::apply(&cc.egui_ctx, true);
        let dark = true;
        let mut app = Self {
            service,
            worker: None,
            account_index: 0,
            folders: Vec::new(),
            current_folder: "INBOX".to_string(),
            messages: Vec::new(),
            selected_uid: None,
            reader: None,
            search: String::new(),
            status: if demo {
                "演示模式：已连接本地 demo 邮箱".to_string()
            } else {
                "就绪".to_string()
            },
            error: None,
            busy: false,
            compose: None,
            settings: None,
            view: View::Mail,
            last_refresh: Instant::now(),
            dark,
            demo,
        };

        if app.accounts().is_empty() {
            app.open_settings();
            app.status = "尚未配置账户，请先在设置里添加".to_string();
            return app;
        }

        let missing_password = app
            .accounts()
            .first()
            .map(|account| {
                !app.service.has_password(&account.name) && !is_loopback(&account.imap.host)
            })
            .unwrap_or(false);
        if missing_password {
            app.open_settings();
        }

        if let Some(cached) = app
            .accounts()
            .first()
            .and_then(|account| app.service.cache().load_folders(&account.name))
        {
            app.folders = cached.folders;
            app.sort_folders();
        }
        app.spawn_worker(&cc.egui_ctx);

        if demo {
            // 演示模式数据在本地内存里，同步预加载一屏内容，让窗口打开即可用。
            app.preload_demo();
        }

        // 自动化/截图辅助：RUSTMAIL_START_VIEW=compose|settings
        match std::env::var("RUSTMAIL_START_VIEW").as_deref() {
            Ok("compose") => {
                let mut state = ComposeState::blank();
                state.to = "李明 <liming@example.com>, 王芳 <wangfang@example.com>".to_string();
                state.subject = "关于下周评审安排的确认".to_string();
                state.body = "李明、王芳：\n\n第一阶段的邮件客户端已经可以演示：收信、发信、附件与本地缓存都已联通。\n\n建议下周三下午过一遍细节，重点看列表密度与阅读栏排版。\n\n如时间合适请回复本邮件。\n\n演示用户".to_string();
                app.start_compose(state);
            }
            Ok("settings") => app.open_settings(),
            _ => {}
        }

        app
    }

    fn accounts(&self) -> &[Account] {
        self.service.accounts()
    }

    fn current_account(&self) -> Option<Account> {
        self.accounts().get(self.account_index).cloned()
    }

    fn list_limit(&self) -> usize {
        self.service.config().ui.list_limit.clamp(20, 500)
    }

    fn config_path(&self) -> std::path::PathBuf {
        self.service.home().join("config.toml")
    }

    fn open_settings(&mut self) {
        let path = self.config_path();
        let state = SettingsState::new(self.service.config(), self.dark, &path);
        self.settings = Some(state);
        self.view = View::Settings;
    }

    fn start_compose(&mut self, state: ComposeState) {
        self.compose = Some(state);
        self.view = View::Compose;
    }

    /// 演示模式下的同步预加载（localhost，开销可忽略）。
    fn preload_demo(&mut self) {
        let Some(account) = self.current_account() else {
            return;
        };
        if let Ok(folders) = self.service.list_folders(&account.name) {
            if !folders.is_empty() {
                self.folders = folders;
                self.sort_folders();
            }
        }
        if let Ok(messages) =
            self.service
                .list_messages(&account.name, "INBOX", self.list_limit(), 0, false, None)
        {
            if !messages.is_empty() {
                let uid = messages[0].uid;
                self.messages = messages;
                self.selected_uid = Some(uid);
                if let Ok(fetched) = self.service.fetch_message(&account.name, "INBOX", uid) {
                    self.reader = Some(fetched.parsed);
                }
            }
        }
        self.status = "演示数据已加载，可以开始体验".to_string();
    }

    /// 文件夹排序：收件箱 → 已发送 → 草稿 → 归档 → 已删除 → 其它。
    fn sort_folders(&mut self) {
        self.folders.sort_by(|a, b| {
            folder_rank(&a.name)
                .cmp(&folder_rank(&b.name))
                .then_with(|| a.name.cmp(&b.name))
        });
    }

    /// 重建工作线程（切换账户、保存设置后调用）。
    fn spawn_worker(&mut self, ctx: &egui::Context) {
        self.worker = None;
        let Some(account) = self.current_account() else {
            return;
        };
        let password = match self.service.password(&account) {
            Ok(password) => password,
            Err(err) => {
                self.error = Some(format!("{err:#}"));
                String::new()
            }
        };
        let cache_root = self.service.home().join("cache");
        let worker = AccountWorker::spawn(account.clone(), password, cache_root, ctx.clone());
        let limit = self.list_limit();
        let folder = if self.current_folder.is_empty() {
            "INBOX".to_string()
        } else {
            self.current_folder.clone()
        };
        worker.send(Job::RefreshFolders);
        worker.send(Job::SelectFolder {
            folder: folder.clone(),
            limit,
            query: None,
        });
        self.current_folder = folder;
        self.worker = Some(worker);
        self.last_refresh = Instant::now();
        self.status = format!("正在连接 {}…", account.email);
    }

    fn request_folder(&mut self, folder: String, query: Option<String>) {
        self.current_folder = folder.clone();
        self.selected_uid = None;
        self.reader = None;
        self.messages.clear();
        if let Some(worker) = &self.worker {
            worker.send(Job::SelectFolder {
                folder,
                limit: self.list_limit(),
                query,
            });
        }
    }

    fn select_message(&mut self, uid: u32) {
        self.selected_uid = Some(uid);
        self.reader = None;
        if let Some(worker) = &self.worker {
            worker.send(Job::LoadBody { uid });
            if self
                .messages
                .iter()
                .find(|m| m.uid == uid)
                .map(|m| !m.is_seen())
                .unwrap_or(false)
            {
                worker.send(Job::SetSeen { uid, seen: true });
            }
        }
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        let mut events = Vec::new();
        if let Some(worker) = &self.worker {
            while let Ok(event) = worker.event_rx.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            self.apply_event(event, ctx);
        }
    }

    fn apply_event(&mut self, event: Event, ctx: &egui::Context) {
        match event {
            Event::Connected => {
                self.status = "已连接".to_string();
                self.error = None;
            }
            Event::Folders(folders) => {
                self.folders = folders;
                self.sort_folders();
                if !self.folders.iter().any(|f| f.name == self.current_folder) {
                    if let Some(first) = self
                        .folders
                        .iter()
                        .find(|f| f.name.eq_ignore_ascii_case("INBOX"))
                        .or_else(|| self.folders.first())
                    {
                        self.request_folder(first.name.clone(), None);
                        ctx.request_repaint();
                    }
                }
            }
            Event::Messages {
                folder,
                messages,
                from_cache,
                ..
            } => {
                if folder != self.current_folder {
                    return;
                }
                if from_cache && !self.messages.is_empty() {
                    return;
                }
                self.messages = messages;
                if self
                    .selected_uid
                    .map(|uid| !self.messages.iter().any(|m| m.uid == uid))
                    .unwrap_or(false)
                {
                    self.selected_uid = None;
                    self.reader = None;
                }
            }
            Event::Body {
                uid,
                message,
                raw_len,
            } => {
                if self.selected_uid == Some(uid) {
                    self.reader = Some(*message);
                    if raw_len > 2 * 1024 * 1024 {
                        self.status = format!(
                            "邮件较大（{}），仅展示正文文本",
                            crate::mime::human_size(raw_len)
                        );
                    }
                }
            }
            Event::Flags { uid, seen } => {
                if let Some(message) = self.messages.iter_mut().find(|m| m.uid == uid) {
                    if seen {
                        if !message
                            .flags
                            .iter()
                            .any(|f| f.eq_ignore_ascii_case("\\Seen"))
                        {
                            message.flags.push("\\Seen".to_string());
                        }
                    } else {
                        message.flags.retain(|f| !f.eq_ignore_ascii_case("\\Seen"));
                    }
                }
            }
            Event::Deleted { uid } => {
                self.messages.retain(|m| m.uid != uid);
                if self.selected_uid == Some(uid) {
                    self.selected_uid = None;
                    self.reader = None;
                }
                self.status = "邮件已删除".to_string();
            }
            Event::Sent { summary } => {
                self.status = summary;
                self.compose = None;
                self.view = View::Mail;
            }
            Event::Status(text) => self.status = text,
            Event::Busy(busy) => self.busy = busy,
            Event::Error { context, message } => {
                self.error = Some(format!("{context}：{message}"));
                self.busy = false;
                if self.view == View::Compose {
                    if let Some(compose) = self.compose.as_mut() {
                        compose.sending = false;
                        compose.error = Some(format!("{context}：{message}"));
                    }
                }
            }
        }
    }

    fn send_compose(&mut self, compose: ComposeState, ctx: &egui::Context) {
        let message = compose.to_message();
        if let Err(err) = message.validate() {
            if let Some(state) = self.compose.as_mut() {
                state.error = Some(err);
            }
            return;
        }
        if let Some(state) = self.compose.as_mut() {
            state.sending = true;
            state.error = None;
        }
        if let Some(worker) = &self.worker {
            worker.send(Job::Send {
                compose: message.clone(),
            });
        }
        self.status = format!("正在发送：{}", message.summary());
        ctx.request_repaint();
    }

    fn save_draft(&mut self, compose: &ComposeState) {
        let message = compose.to_message();
        let account = self.current_account().map(|a| a.name).unwrap_or_default();
        match self.service.drafts().save(&account, &message) {
            Ok(path) => {
                self.status = format!("草稿已保存：{}", path.display());
                self.compose = None;
                self.view = View::Mail;
            }
            Err(err) => {
                if let Some(state) = self.compose.as_mut() {
                    state.error = Some(format!("{err:#}"));
                }
            }
        }
    }

    fn open_html(&mut self, message: &ParsedMessage) {
        let Some(html) = &message.html else {
            self.error = Some("这封邮件没有 HTML 正文".to_string());
            return;
        };
        let path =
            std::env::temp_dir().join(format!("rustmail-{}.html", uuid::Uuid::new_v4().simple()));
        if let Err(err) = std::fs::write(&path, html) {
            self.error = Some(format!("写入临时文件失败：{err}"));
            return;
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", ""])
                .arg(&path)
                .spawn();
        }
        self.status = format!("已在浏览器中打开：{}", path.display());
    }

    // ---------- 界面 ----------

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (escape, ctrl_n, f5) = ctx.input(|input| {
            (
                input.key_pressed(Key::Escape),
                input.modifiers.ctrl && input.key_pressed(Key::N),
                input.key_pressed(Key::F5),
            )
        });
        if ctrl_n {
            self.start_compose(ComposeState::blank());
        }
        if f5 {
            self.refresh(ctx);
        }
        if escape && self.view != View::Mail {
            if self.view == View::Compose {
                self.compose = None;
            }
            self.view = View::Mail;
        }
    }

    fn toolbar_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("📬 RustMail").heading());
            ui.separator();

            if self.accounts().len() > 1 {
                let current = self
                    .current_account()
                    .map(|a| a.display_name_or_email().to_string())
                    .unwrap_or_default();
                let mut selected = self.account_index;
                egui::ComboBox::from_id_salt("account-switch")
                    .selected_text(current)
                    .width(180.0)
                    .show_ui(ui, |ui| {
                        for (index, account) in self.accounts().iter().enumerate() {
                            ui.selectable_value(
                                &mut selected,
                                index,
                                format!("{} · {}", account.name, account.email),
                            );
                        }
                    });
                if selected != self.account_index {
                    self.account_index = selected;
                    self.current_folder = "INBOX".to_string();
                    self.view = View::Mail;
                    self.spawn_worker(ctx);
                }
                ui.separator();
            }

            let folder_name = self
                .folders
                .iter()
                .find(|f| f.name == self.current_folder)
                .map(|f| f.display_name().to_string())
                .unwrap_or_else(|| self.current_folder.clone());
            ui.label(RichText::new(folder_name).strong());

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("设置").clicked() {
                    self.open_settings();
                }
                if ui
                    .add(egui::Button::new("写邮件").fill(theme::ACCENT))
                    .clicked()
                {
                    self.start_compose(ComposeState::blank());
                }
                if ui.button("刷新").clicked() {
                    self.refresh(ctx);
                }

                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("按主题搜索，回车执行")
                        .desired_width(210.0),
                );
                if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    let query = self.search.trim().to_string();
                    let folder = self.current_folder.clone();
                    if query.is_empty() {
                        self.request_folder(folder, None);
                    } else {
                        self.request_folder(folder, Some(query));
                    }
                }
                ui.label("搜索");
            });
        });
    }

    fn sidebar_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("文件夹").strong());
        ui.add_space(2.0);
        let folders = self.folders.clone();
        let mut clicked: Option<String> = None;
        for folder in &folders {
            let selected = folder.name == self.current_folder;
            let text = match folder.unread {
                Some(unread) if unread > 0 => {
                    format!("{}  ({})", folder.display_name(), unread)
                }
                _ => folder.display_name(),
            };
            let is_unread = folder.unread.unwrap_or(0) > 0;
            let label = if is_unread {
                RichText::new(text).strong()
            } else {
                RichText::new(text)
            };
            if ui.selectable_label(selected, label).clicked() {
                clicked = Some(folder.name.clone());
            }
        }
        if let Some(folder) = clicked {
            self.view = View::Mail;
            self.request_folder(folder, None);
        }

        ui.add_space(10.0);
        ui.separator();
        ui.label(RichText::new("快捷操作").strong());
        if ui.button("＋ 写邮件").clicked() {
            self.start_compose(ComposeState::blank());
        }
        if !self.search.trim().is_empty() && ui.button("清除搜索").clicked() {
            self.search.clear();
            let folder = self.current_folder.clone();
            self.request_folder(folder, None);
        }
        if self.demo {
            ui.add_space(8.0);
            ui.label(
                RichText::new("演示模式：内置 mock IMAP/SMTP\n数据仅存在于内存")
                    .small()
                    .color(theme::secondary_text(ui)),
            );
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(6.0);
            if let Some(account) = self.current_account() {
                ui.label(RichText::new(account.email).small());
            }
        });
    }

    fn list_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            let title = self
                .folders
                .iter()
                .find(|f| f.name == self.current_folder)
                .map(|f| f.display_name().to_string())
                .unwrap_or_else(|| self.current_folder.clone());
            ui.label(RichText::new(title).size(16.0).strong());
            ui.label(
                RichText::new(format!("{} 封", self.messages.len()))
                    .small()
                    .color(theme::secondary_text(ui)),
            );
            if self.busy {
                ui.spinner();
            }
        });
        ui.separator();

        if self.messages.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("这里还没有邮件").color(theme::secondary_text(ui)));
            });
            return;
        }

        let rows = self.messages.clone();
        let mut newly_selected: Option<u32> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for message in &rows {
                    let selected = self.selected_uid == Some(message.uid);
                    let unread = !message.is_seen();
                    let fill = if selected {
                        ui.visuals().selection.bg_fill
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let frame = egui::Frame::group(ui.style())
                        .fill(fill)
                        .stroke(egui::Stroke::NONE)
                        .inner_margin(egui::Margin::symmetric(6, 3))
                        .corner_radius(egui::CornerRadius::same(4));
                    let row = frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (dot_rect, _) = ui
                                .allocate_exact_size(egui::vec2(12.0, 14.0), egui::Sense::hover());
                            if unread {
                                ui.painter()
                                    .circle_filled(dot_rect.center(), 4.0, theme::ACCENT);
                            }
                            let sender = message.from_display();
                            let subject = message.subject_or_placeholder().to_string();
                            let sender_text = if unread {
                                RichText::new(sender).strong()
                            } else {
                                RichText::new(sender)
                            };
                            ui.add_sized([150.0, 20.0], egui::Label::new(sender_text).truncate());
                            let remaining = (ui.available_width() - 116.0).max(120.0);
                            let subject_text = if unread {
                                RichText::new(subject).strong()
                            } else {
                                RichText::new(subject)
                            };
                            ui.add_sized(
                                [remaining, 20.0],
                                egui::Label::new(subject_text).truncate(),
                            );
                            ui.add_sized(
                                [96.0, 20.0],
                                egui::Label::new(
                                    RichText::new(message.date_local())
                                        .small()
                                        .color(theme::secondary_text(ui)),
                                )
                                .truncate(),
                            );
                        });
                    });
                    let response = ui.interact(
                        row.response.rect,
                        ui.scope_id().with(("mail-row", message.uid)),
                        egui::Sense::click(),
                    );
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        newly_selected = Some(message.uid);
                    }
                    ui.separator();
                }
            });

        if let Some(uid) = newly_selected {
            self.select_message(uid);
            ctx.request_repaint();
        }
    }

    fn reader_ui(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let Some(message) = self.reader.clone() else {
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("选择一封邮件以阅读").color(theme::secondary_text(ui)));
            });
            return;
        };
        let uid = self.selected_uid.unwrap_or_default();
        let mut action = ReaderAction::None;

        ui.add_space(4.0);
        ui.label(RichText::new(&message.subject).size(18.0).strong());
        ui.add_space(4.0);
        ui.label(format!(
            "发件人：{}",
            crate::model::join_addresses(&message.from)
        ));
        if !message.to.is_empty() {
            ui.label(
                RichText::new(format!(
                    "收件人：{}",
                    crate::model::join_addresses(&message.to)
                ))
                .small(),
            );
        }
        if !message.cc.is_empty() {
            ui.label(
                RichText::new(format!(
                    "抄送：{}",
                    crate::model::join_addresses(&message.cc)
                ))
                .small(),
            );
        }
        ui.label(
            RichText::new(format!("时间：{}", format_local_date(&message.date)))
                .small()
                .color(theme::secondary_text(ui)),
        );

        ui.horizontal_wrapped(|ui| {
            if ui.button("回复").clicked() {
                action = ReaderAction::Reply;
            }
            if ui.button("转发").clicked() {
                action = ReaderAction::Forward;
            }
            let seen = self
                .messages
                .iter()
                .find(|m| m.uid == uid)
                .map(|m| m.is_seen())
                .unwrap_or(true);
            if ui
                .button(if seen { "标记未读" } else { "标记已读" })
                .clicked()
            {
                action = ReaderAction::MarkSeen(!seen);
            }
            if ui.button("删除").clicked() {
                action = ReaderAction::Delete;
            }
            if message.html.is_some() && ui.button("用浏览器看 HTML").clicked() {
                action = ReaderAction::OpenHtml;
            }
        });

        if !message.attachments.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("附件").strong());
                for attachment in &message.attachments {
                    let label = format!(
                        "{}（{}）",
                        attachment.name,
                        crate::mime::human_size(attachment.size)
                    );
                    if ui.button(label).on_hover_text("点击保存到本地").clicked() {
                        action = ReaderAction::SaveAttachment(attachment.index);
                    }
                }
            });
        }

        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(&message.text).size(14.0))
                        .selectable(true)
                        .wrap(),
                );
            });

        match action {
            ReaderAction::None => {}
            ReaderAction::MarkSeen(seen) => {
                if let Some(worker) = &self.worker {
                    worker.send(Job::SetSeen { uid, seen });
                }
            }
            ReaderAction::Delete => {
                if let Some(worker) = &self.worker {
                    worker.send(Job::Delete { uid });
                }
            }
            ReaderAction::Reply => {
                let state = ComposeState::reply(&message);
                self.start_compose(state);
            }
            ReaderAction::Forward => {
                let state = ComposeState::forward(&message);
                self.start_compose(state);
            }
            ReaderAction::OpenHtml => self.open_html(&message),
            ReaderAction::SaveAttachment(index) => {
                let name = message
                    .attachments
                    .iter()
                    .find(|a| a.index == index)
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "attachment".to_string());
                if let Some(path) = rfd::FileDialog::new().set_file_name(&name).save_file() {
                    if let Some(worker) = &self.worker {
                        worker.send(Job::SaveAttachment {
                            uid,
                            index,
                            path: path.display().to_string(),
                        });
                    }
                }
            }
        }
    }

    fn compose_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(mut compose) = self.compose.take() else {
            self.view = View::Mail;
            return;
        };
        let action = compose.ui_inline(ui);
        match action {
            ComposeAction::Send => {
                self.compose = Some(compose.clone());
                self.send_compose(compose, ctx);
            }
            ComposeAction::SaveDraft => {
                self.save_draft(&compose);
                self.compose = None;
            }
            ComposeAction::AddAttachment => {
                if let Some(paths) = rfd::FileDialog::new().pick_files() {
                    for path in paths {
                        compose.add_attachment(path.display().to_string());
                    }
                }
                self.compose = Some(compose);
            }
            ComposeAction::Close => {
                self.compose = None;
                self.view = View::Mail;
            }
            ComposeAction::None => {
                self.compose = Some(compose);
            }
        }
    }

    fn settings_view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let Some(mut settings) = self.settings.take() else {
            self.view = View::Mail;
            return;
        };
        let accounts = self.accounts().to_vec();
        let dark_before = settings.dark;
        let action = settings.ui_inline(ui, &accounts);
        self.dark = settings.dark;
        if self.dark != dark_before {
            theme::apply(ctx, self.dark);
        }
        match action {
            SettingsAction::Save(account, password) => {
                let account = *account;
                match self
                    .service
                    .upsert_account(account.clone(), password.as_deref())
                {
                    Ok(()) => {
                        settings.load_account(&account);
                        settings.message_is_error = false;
                        settings.message = Some(format!("账户 {} 已保存", account.name));
                        self.status = "账户已保存".to_string();
                        if let Some(index) =
                            self.accounts().iter().position(|a| a.name == account.name)
                        {
                            self.account_index = index;
                        }
                        self.spawn_worker(ctx);
                        self.view = View::Mail;
                        self.settings = Some(settings);
                    }
                    Err(err) => {
                        settings.message_is_error = true;
                        settings.message = Some(format!("保存失败：{err:#}"));
                        self.settings = Some(settings);
                    }
                }
            }
            SettingsAction::Delete(name) => match self.service.remove_account(&name) {
                Ok(()) => {
                    settings.clear_form();
                    settings.message_is_error = false;
                    settings.message = Some(format!("账户 {} 已删除", name));
                    if self.account_index >= self.accounts().len() {
                        self.account_index = 0;
                    }
                    self.worker = None;
                    if self.accounts().is_empty() {
                        self.view = View::Settings;
                    } else {
                        self.spawn_worker(ctx);
                        self.view = View::Mail;
                    }
                    self.settings = Some(settings);
                }
                Err(err) => {
                    settings.message_is_error = true;
                    settings.message = Some(format!("删除失败：{err:#}"));
                    self.settings = Some(settings);
                }
            },
            SettingsAction::Close => {
                self.settings = None;
                self.view = View::Mail;
            }
            SettingsAction::None => {
                self.settings = Some(settings);
            }
        }
    }

    fn status_ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.busy {
                ui.spinner();
            }
            ui.label(RichText::new(&self.status).small());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.error.is_some() && ui.button("清除错误").clicked() {
                    self.error = None;
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(0xD9, 0x3B, 0x3B), error);
                }
            });
        });
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if let Some(worker) = &self.worker {
            worker.send(Job::RefreshFolders);
            worker.send(Job::SelectFolder {
                folder: self.current_folder.clone(),
                limit: self.list_limit(),
                query: None,
            });
        }
        self.last_refresh = Instant::now();
        ctx.request_repaint();
    }
}

impl eframe::App for MailApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);

        // 定时刷新（时间间隔来自账户配置）
        let refresh_secs = self
            .current_account()
            .map(|a| a.refresh_secs.max(10))
            .unwrap_or(60);
        if self.last_refresh.elapsed().as_secs() >= refresh_secs && !self.busy {
            self.refresh(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        self.handle_shortcuts(&ctx);

        egui::Panel::top("toolbar")
            .frame(egui::Frame::side_top_panel(ui.style()))
            .show(ui, |ui| self.toolbar_ui(ui, &ctx));

        egui::Panel::bottom("status")
            .frame(egui::Frame::side_top_panel(ui.style()))
            .show(ui, |ui| self.status_ui(ui));

        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(200.0)
            .min_size(160.0)
            .show(ui, |ui| self.sidebar_ui(ui));

        match self.view {
            View::Mail => {
                egui::Panel::right("reader")
                    .resizable(true)
                    .default_size(540.0)
                    .min_size(320.0)
                    .show(ui, |ui| self.reader_ui(ui, &ctx));
                egui::CentralPanel::default().show(ui, |ui| self.list_ui(ui, &ctx));
            }
            View::Compose => {
                egui::CentralPanel::default().show(ui, |ui| self.compose_view(ui, &ctx));
            }
            View::Settings => {
                egui::CentralPanel::default().show(ui, |ui| self.settings_view(ui, &ctx));
            }
        }

        // 让后台线程的结果及时反映到界面上
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
    }
}

fn is_loopback(host: &str) -> bool {
    host == "127.0.0.1" || host == "localhost" || host == "::1"
}

/// 常见文件夹的排序权重。
fn folder_rank(name: &str) -> u8 {
    let leaf = name.rsplit(['/', '.']).next().unwrap_or(name);
    match leaf.to_ascii_uppercase().as_str() {
        "INBOX" => 0,
        "SENT" | "SENT ITEMS" | "SENT MESSAGES" => 1,
        "DRAFTS" => 2,
        "ARCHIVE" => 3,
        "TRASH" | "DELETED ITEMS" => 4,
        "JUNK" | "SPAM" => 5,
        _ => 6,
    }
}

/// 把 RFC3339 时间格式化为本地 `2026-12-09 14:20`。
fn format_local_date(date: &Option<String>) -> String {
    date.as_deref()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "未知时间".to_string())
}

/// 启动桌面界面（阻塞直到窗口关闭）。
pub fn launch(service: MailService, demo: bool, renderer: eframe::Renderer) -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([1000.0, 640.0])
            .with_title("RustMail 邮件客户端"),
        ..Default::default()
    };
    eframe::run_native(
        "RustMail",
        options,
        Box::new(move |cc| Ok(Box::new(MailApp::new(cc, service, demo)))),
    )
}
