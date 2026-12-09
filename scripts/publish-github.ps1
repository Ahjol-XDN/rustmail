# 把 RustMail 发布到 GitHub（创建仓库 + 推送 + 创建 Release 上传 zip）
#
# 前置条件：
#   1. 本机可以访问 github.com（HTTPS 443 / API），否则任何命令都会失败；
#   2. gh 已登录：gh auth status 显示 Logged in；
#   3. 仓库已 commit 并使用 main 分支（脚本会检查）。
#
# 用法：
#   pwsh -File scripts/publish-github.ps1                              # 私有仓库 rustmail
#   pwsh -File scripts/publish-github.ps1 -Visibility public           # 公开仓库
#   pwsh -File scripts/publish-github.ps1 -Repo rustmail -Tag v0.1.0
#
# 说明：脚本不写任何 token 到磁盘，全部通过 gh 的登录态完成。

param(
    [string]$Owner = "Ahjol-XDN",
    [string]$Repo = "rustmail",
    [ValidateSet("private", "public")]
    [string]$Visibility = "private",
    [string]$Tag = "",
    [switch]$SkipPackage
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ([string]::IsNullOrWhiteSpace($Tag)) {
    $version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    $Tag = "v$version"
}
$version = $Tag.TrimStart('v')

function Get-Gh {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA "GitHubCLI\gh.exe"),
        "C:\Users\Administrator\AppData\Local\GitHubCLI\gh.exe"
    )
    foreach ($candidate in $candidates) {
        if (Test-Path $candidate) { return $candidate }
    }
    $command = Get-Command gh -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    throw "找不到 gh.exe，请先安装 GitHub CLI"
}

$gh = Get-Gh

Write-Host "==> 检查 gh 登录状态"
& $gh auth status 2>&1 | Out-String | Write-Host
if ($LASTEXITCODE -ne 0) {
    throw "gh 未登录或网络不可达。请先在本机执行：gh auth login（或 gh auth refresh -h github.com）"
}

Write-Host "==> 检查 git 状态"
$branch = (git rev-parse --abbrev-ref HEAD).Trim()
if ($branch -ne "main") { throw "当前分支是 $branch，请先切到 main" }
$dirty = (git status --porcelain)
if ($dirty) { throw "工作区不干净，请先提交改动：`n$dirty" }

if (-not $SkipPackage) {
    Write-Host "==> 打包"
    & (Join-Path $PSScriptRoot "package.ps1") -Version $version
    if ($LASTEXITCODE -ne 0) { throw "打包失败" }
}
$zip = Join-Path $root "dist\rustmail-$version-windows-x64.zip"
if (-not (Test-Path $zip)) { throw "找不到发布包：$zip" }

Write-Host "==> 创建远端仓库（已存在则跳过）"
$fullName = "$Owner/$Repo"
$exists = & $gh repo view $fullName --json name 2>$null
if ($LASTEXITCODE -ne 0) {
    & $gh repo create $fullName "--$Visibility" --source . --remote origin --push
    if ($LASTEXITCODE -ne 0) { throw "创建仓库失败" }
} else {
    if (-not (git remote | Select-String -Quiet '^origin$')) {
        git remote add origin "https://github.com/$fullName.git"
    }
    git push -u origin main
    if ($LASTEXITCODE -ne 0) { throw "推送 main 失败" }
}

Write-Host "==> 推送标签 $Tag"
git tag -f -a $Tag -m "RustMail $Tag" 2>$null
git push -f origin $Tag
if ($LASTEXITCODE -ne 0) { throw "推送标签失败" }

Write-Host "==> 创建 Release 并上传发布包"
$title = "RustMail $Tag · Windows x64"
$notes = @"
Rust 邮件客户端：egui 桌面界面 + CLI + MCP stdio 服务器，共用一套 IMAP/SMTP 实现，内置演示服务器。

- 桌面界面：三栏布局、中文界面、写信/设置视图、附件保存、暗色主题
- 收信：IMAP（隐式 TLS / STARTTLS / 明文），列表/正文懒加载/已读/删除/主题搜索/本地缓存
- 发信：自实现 SMTP（AUTH PLAIN/LOGIN），发送后自动归档到「已发送」
- MCP：10 个工具，支持 --read-only 与 send_message --dry_run
- 演示模式：`--demo` 内置 mock IMAP/SMTP，离线即可体验完整收发

下载 `rustmail-$version-windows-x64.zip`，解压后：
    .\rustmail-gui.exe --demo        # 直接体验
    .\rustmail.exe accounts add      # 添加真实账户（密码用 DPAPI 加密）

校验和见包内 SHA256SUMS.txt。
"@
& $gh release create $Tag $zip --title $title --notes $notes
if ($LASTEXITCODE -ne 0) { throw "创建 Release 失败" }

Write-Host ""
Write-Host "发布完成："
& $gh release view $Tag --repo $fullName --json url --jq .url
