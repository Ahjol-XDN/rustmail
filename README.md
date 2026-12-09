# RustMail · Rust 邮件客户端（GUI + CLI + MCP）

一个用 Rust 写的桌面邮件客户端：**egui 图形界面**、**命令行**、**MCP stdio 服务器**三种入口共用同一套 IMAP/SMTP 协议实现，并内置本地 mock 邮件服务器，开箱即可离线体验完整收发链路。

![主界面](docs/screenshots/main.png)

| 写邮件 | 设置 |
| --- | --- |
| ![写信](docs/screenshots/compose.png) | ![设置](docs/screenshots/settings.png) |

## 功能

- **收信（IMAP）**：文件夹列表与未读数、邮件列表（最新优先）、正文懒加载、已读/未读、删除（标记 + EXPUNGE）、主题搜索、本地 JSON 缓存（先显示缓存再刷新）。
- **发信（SMTP）**：自己实现的 SMTP 客户端，支持隐式 TLS（465）、STARTTLS（587）、明文，认证支持 `AUTH PLAIN` 与 `AUTH LOGIN`；发送后自动把副本 APPEND 到「已发送」。
- **MIME**：RFC 5322 头部、RFC 2047 主题/显示名编码、base64 正文、`multipart/mixed` 附件、RFC 2231 中文附件名；解析侧用 `mail-parser`，HTML-only 邮件自动转纯文本展示（**不引入 WebView，不执行脚本**）。
- **界面（中文）**：三栏布局（文件夹 / 列表 / 阅读栏）、未读高亮、附件保存、回复/转发、写信页、账户设置页（常用邮箱一键填好服务器参数）、暗色/浅色主题、快捷键（`Ctrl+N` 写信、`F5` 刷新、`Esc` 返回）。
- **CLI**：账户管理、列文件夹、列邮件、读邮件、发邮件、标记、删除、输出 `--json`，便于脚本与自动化。
- **MCP**：把邮箱能力暴露成 10 个工具给 AI 代理（读列表/读正文/搜索/发信/标记/删除/存附件/连接检查），支持 `--read-only` 与 `send_message` 的 `dry_run`。
- **演示模式**：`--demo` 在进程内启动 mock IMAP + SMTP（明文、仅 127.0.0.1），预置 12 封中文邮件，无需任何账号密码即可体验/回归测试。

## 快速开始

### 安装版（推荐）

从 [Releases](https://github.com/Ahjol-XDN/rustmail/releases) 下载 `RustMail-<版本>-setup.exe`，双击安装：

- 安装向导为**简体中文**，离线安装，不需要额外下载；
- 安装到当前用户（`%LOCALAPPDATA%\Programs\RustMail`），**不需要管理员权限**；
- 自动创建开始菜单（RustMail / 演示模式 / 说明 / 卸载）；可选创建桌面快捷方式；
- 自带卸载器；卸载**不会**删除 `%APPDATA%\rustmail` 里的账户配置与缓存；
- 安装完成后可直接勾选「立即启动 RustMail」；界面版链接为 Windows GUI 子系统，启动时**不会弹出控制台黑窗口**（启动失败会弹原生错误提示框，而不是静默退出）。

> 注意：在受限的 DSH 工作区目录（`D:\dsh\4\...`）里直接运行安装包会被环境拦截，请先把安装包复制到下载目录等普通位置再运行（详见「已知限制」）。

### 便携版 / 源码运行

环境：Windows + Rust stable（本机验证于 1.100.1 MSVC）。**本仓库依赖已预置在本地 cargo 缓存，仓库自带 `.cargo/config.toml` 强制离线构建**（外网 crates.io 不可达时也能编译）。

```powershell
# 1. 界面（演示模式，无需配置）
cargo run --offline --bin rustmail-gui -- --demo

# 2. 命令行（演示模式）
cargo run --offline --bin rustmail -- --demo folders --account demo
cargo run --offline --bin rustmail -- --demo list --account demo --limit 5
cargo run --offline --bin rustmail -- --demo read --account demo --uid 10
cargo run --offline --bin rustmail -- --demo send --account demo --to me@example.com --subject 你好 --body 这是一封测试邮件

# 3. MCP 服务器（stdio，演示数据）
cargo run --offline --bin rustmail-mcp -- --demo

# 正式构建（调试版约 1 分钟增量、首次约 7 分钟）
cargo build --offline
```

产物：`target\debug\rustmail-gui.exe`、`target\debug\rustmail.exe`、`target\debug\rustmail-mcp.exe`。

## 配置真实邮箱

配置文件默认在 `%APPDATA%\rustmail\config.toml`（可用 `--config <目录>` 或环境变量 `RUSTMAIL_HOME` 指定）。可直接复制 [`config.example.toml`](config.example.toml)。

**设置页（`设置 → ＋新建账户`）**顶部有「常用邮箱」：点一下 `QQ 邮箱 / 网易 163 / 网易 126 / Gmail / Outlook / 阿里邮箱` 就自动填好 IMAP/SMTP 服务器、端口、加密方式和「已发送」文件夹名；只填邮箱地址时也会按域名自动补齐。剩下的只要填密码或授权码，点「测试连接」即可验证。

推荐用 CLI 交互式添加（密码用 Windows DPAPI 加密，**不会写进配置文件**）：

```powershell
cargo run --offline --bin rustmail -- accounts add
# 依次输入：账户名、邮箱地址、IMAP 服务器/端口/加密方式、SMTP 服务器/端口、密码或客户端授权码
cargo run --offline --bin rustmail -- accounts test --name work
```

常见服务商：

| 服务商 | IMAP | SMTP | 备注 |
| --- | --- | --- | --- |
| QQ 邮箱 | `imap.qq.com:993` 隐式 TLS | `smtp.qq.com:465` 隐式 TLS | 密码处填「授权码」 |
| 163 邮箱 | `imap.163.com:993` | `smtp.163.com:465` | 需要授权码 |
| Gmail | `imap.gmail.com:993` | `smtp.gmail.com:587` STARTTLS | 需应用专用密码 |
| 自建 | 按服务端设置 | 按服务端设置 | 自签证书可打开 `insecure = true` |

> 说明：本机实测 HTTPS/TLS 握手被环境拦截（schannel `SEC_E_NO_CREDENTIALS`），所以**真实邮箱登录需要在网络正常、TLS 可用的机器上验证**；协议实现本身由内置 mock 服务器做了端到端测试（见下文）。

## 命令行

```text
rustmail [--config DIR] [--json] [--demo] <命令>

  gui [--renderer glow|wgpu]        启动图形界面
  accounts list|add|remove|test     账户管理
  folders --account A               列出文件夹（含未读数）
  list --account A --folder INBOX --limit 20 [--unread] [--query 关键词]
  read --account A --folder F --uid U [--raw] [--attachment N --out 路径]
  send --account A --to X[,Y] [--cc ...] --subject S (--body T | --body-file F) [--attach P]...
  mark --account A --folder F --uid U [--unread]
  delete --account A --folder F --uid U [--expunge]
  demo-server [--imap-port 1143] [--smtp-port 1025]   前台跑 mock 服务器，可用其它客户端连
  mcp [--read-only]                 以 MCP stdio 方式运行
```

`--json` 时 stdout 只输出结构化数据，日志走 stderr。

## MCP 接入

`rustmail-mcp` 是标准 MCP stdio 服务器，任何支持 MCP 的客户端都可以接入：

```json
{
  "mcpServers": {
    "rustmail": {
      "command": "C:\\path\\to\\rustmail-mcp.exe",
      "args": ["--config", "C:\\Users\\you\\AppData\\Roaming\\rustmail"]
    }
  }
}
```

只想试玩、不接真实邮箱时：

```json
{ "mcpServers": { "rustmail-demo": { "command": "C:\\path\\to\\rustmail-mcp.exe", "args": ["--demo"] } } }
```

工具清单：

| 工具 | 说明 |
| --- | --- |
| `list_accounts` | 列出账户（含是否已保存密码） |
| `list_folders` | 文件夹与未读数 |
| `list_messages` | 邮件头列表，支持 `limit/offset/unread_only/query` |
| `get_message` | 正文（纯文本）+ 附件清单 |
| `search_messages` | 按主题搜索 |
| `send_message` | 发信，支持附件与 `dry_run` |
| `mark_message` | 已读/未读 |
| `delete_message` | 删除（destructive） |
| `save_attachment` | 保存附件到指定目录 |
| `account_status` | IMAP/SMTP 连接自检 |

`--read-only` 会拒绝 `send_message`、`mark_message`、`delete_message`。

## 架构

```
src/
  config.rs            账户/服务器配置、路径解析（TOML）
  secrets.rs           密码保管（Windows DPAPI，密文落盘 secrets.bin）
  model.rs             地址/文件夹/邮件头/正文/草稿数据模型
  mime/mod.rs          RFC 5322 + MIME 构建（RFC2047/RFC2231/base64）
  mail/parse.rs        mail-parser 封装：头部解析、正文、附件、HTML→文本
  mail/imap_client.rs  IMAP：TLS/STARTTLS/明文、文件夹、列表、正文、Flags、删除、APPEND
  mail/smtp.rs         自实现 SMTP 客户端（AUTH PLAIN/LOGIN、dot-stuffing）
  mail/mod.rs          协议层公共工具
  demo/                内置 mock IMAP/SMTP 服务器与种子邮件
  store.rs             邮件列表/文件夹缓存、草稿
  service.rs           业务门面（会话池 + 缓存 + 发信归档），CLI/MCP 共用
  worker.rs            GUI 后台线程（Job/Event 通道，界面永不做阻塞 IO）
  gui/                 egui 界面：主视图、写信视图、设置视图、主题
  mcp.rs               rmcp 3.12 MCP 服务器（stdio，10 个工具）
  bin/rustmail.rs      CLI
  bin/rustmail-gui.rs  GUI 入口
  bin/rustmail-mcp.rs  MCP 入口
tests/                 IMAP/SMTP 协议、CLI、MCP stdio、GUI worker 集成测试
```

数据流：界面 → `Job` → worker 线程（持有 IMAP 会话，做阻塞 IO）→ `Event` → 界面状态；CLI/MCP 走 `MailService`（会话池复用连接）。所有网络操作都有超时，连接失效时自动重连一次。

## 安全

- 密码使用 **Windows DPAPI**（按当前用户加密）保存，配置文件不含密码，日志/错误信息不含密码。
- 不加载 WebView、不渲染 HTML：HTML 正文由 `mail-parser` 转为纯文本；需要原文时提供「用浏览器看 HTML」按钮（写临时文件后交给系统浏览器）。
- 演示服务器只监听 `127.0.0.1`，数据仅存在内存。
- 自签证书需要显式打开 `insecure = true`，默认严格校验证书与主机名。

## 测试与验证

```powershell
cargo fmt --check
cargo clippy --offline --all-targets -- -D warnings
cargo test --offline
```

本机结果：**65 个测试全部通过**（52 单元 + 13 集成），clippy `-D warnings` 干净，`cargo fmt --check` 干净。

> 在受限沙箱（例如 DSH 工作区）里跑测试时，测试进程可能被禁止在工作区外创建临时目录（`os error 5`），
> 先把临时目录指到工作区内即可：
> `$env:TEMP = "$PWD\target\testtmp"; $env:TMP = $env:TEMP; New-Item -ItemType Directory -Force $env:TEMP`

集成测试覆盖：

- `tests/imap_protocol.rs`：真实 IMAP 客户端代码驱动 mock 服务器——登录、文件夹、列表、正文、已读、主题搜索、APPEND、删除、未读统计。
- `tests/smtp_protocol.rs`：真实 SMTP 投递到 mock 服务器，再解析落库邮件校验中文主题/收件人/附件。
- `tests/worker_flow.rs`：GUI 后台线程的刷新→列表→读正文→标记→发信事件流。
- `tests/cli_smoke.rs`：直接运行 `rustmail.exe --demo --json ...`，校验 JSON 输出与错误码。
- `tests/mcp_stdio.rs`：以子进程方式跑 `rustmail-mcp --demo`，完成 `initialize → tools/list → tools/call`，验证发信后「已发送」可见、只读模式拒绝删除、`dry_run` 不投递。

界面回归：`EFRAME_SCREENSHOT_TO` + `RUSTMAIL_START_VIEW=main|compose|settings` 可导出截图，仓库中的 `docs/screenshots/*.png` 即由此生成。

## 已知限制

- 仅面向 Windows（DPAPI、路径、默认渲染后端）；其它平台需替换 `secrets.rs` 的加密实现。
- 未实现 OAuth2/XOAUTH2（Gmail/Outlook 需要应用专用密码）；未实现 IMAP IDLE（改用定时轮询，间隔可配置）。
- HTML 邮件以纯文本呈现，不还原排版与内嵌图片。
- 本机 TLS 被环境拦截，真实邮箱链路未能在此环境实测（协议实现与 mock 服务器已端到端验证）。
- 界面使用内嵌视图而非浮动窗口（当前 eframe 的 `App::ui` 模型下浮动窗口无法稳定绘制）。
- **在 DSH 沙箱的工作区目录（如 `D:\dsh\4\...`）内直接运行 Inno Setup 安装包会以退出码 1 失败**（工作区路径被环境限制）；把 `RustMail-*-setup.exe` 复制到下载目录等普通位置再运行即可，安装/卸载本身已实测通过。

## 打包与发布

```powershell
# 生成便携版 zip + Windows 安装包（安装包需要 Inno Setup 6）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1
# 只打 zip，不构建安装包
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package.ps1 -SkipInstaller
# 单独构建安装包：dist\RustMail-<版本>-setup.exe
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-installer.ps1

# 发布到 GitHub：推送 main + tag + 建/更新 Release 并上传 zip 与安装包
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\publish-github.ps1                        # 默认私有仓库 Ahjol-XDN/rustmail
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\publish-github.ps1 -Visibility public     # 公开仓库
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\publish-github.ps1 -SkipPackage           # 复用已有 dist 包
```

- 安装包由 [Inno Setup 6](https://jrsoftware.org/isinfo.php) 编译（`winget install JRSoftware.InnoSetup`），脚本 `installer\rustmail.iss` 里定义了安装路径、开始菜单、卸载项与可选桌面快捷方式；未安装 Inno Setup 时打包会跳过安装包并给出警告。
- `publish-github.ps1` 依赖 `gh auth login` 的登录态（不会把 token 写进任何文件），启动时会检查登录、分支与工作区状态；Release 已存在时会覆盖上传资产并更新说明。
- 脚本文件以 UTF-8 BOM 保存（Windows PowerShell 5.1 需要），且统一用 `-ExecutionPolicy Bypass` 运行。

## 许可证

MIT，见 [LICENSE](LICENSE)。
