# 把 RustMail 发布到 GitHub（创建仓库 + 推送 + 创建 Release 上传 zip）
#
# 前置条件：
#   1. 本机可以访问 github.com（HTTPS 443 / API），否则任何命令都会失败；
#   2. gh 已登录：gh auth status 显示 Logged in；
#   3. 仓库已 commit 并使用 main 分支（脚本会检查）。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\publish-github.ps1
#   ... -Visibility public      # 公开仓库（默认 private）
#   ... -Repo rustmail -Tag v0.1.0
#   ... -SkipPackage            # 复用已有 dist 包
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

# 统一执行原生命令：捕获输出与退出码，避免 PowerShell 5.1 把 stderr 当成终止错误
function Invoke-Native {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$Arguments = @()
    )
    $previous = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $output = & $FilePath @Arguments 2>&1 | Out-String
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    return [pscustomobject]@{ Output = $output.Trim(); Code = $code }
}

# 网络预检：GitHub 的 443 端口必须可连，否则后面每个命令都会超时
function Test-Tcp {
    param([string]$HostName, [int]$Port = 443, [int]$TimeoutMs = 6000)
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        return $client.ConnectAsync($HostName, $Port).Wait($TimeoutMs)
    } catch {
        return $false
    } finally {
        $client.Dispose()
    }
}

if ([string]::IsNullOrWhiteSpace($Tag)) {
    $version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    $Tag = "v$version"
}
$version = $Tag.TrimStart('v')

$ghCandidates = @(
    (Join-Path $env:LOCALAPPDATA "GitHubCLI\gh.exe"),
    "C:\Users\Administrator\AppData\Local\GitHubCLI\gh.exe"
)
$gh = $ghCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $gh) {
    $command = Get-Command gh -ErrorAction SilentlyContinue
    if ($command) { $gh = $command.Source } else { throw "找不到 gh.exe，请先安装 GitHub CLI" }
}

Write-Host "==> 网络预检（github.com / api.github.com:443）"
$apiOk = Test-Tcp "api.github.com" 443
$webOk = Test-Tcp "github.com" 443
Write-Host ("    github.com:443     = " + $(if ($webOk) { "可连" } else { "不可连" }))
Write-Host ("    api.github.com:443 = " + $(if ($apiOk) { "可连" } else { "不可连" }))
if (-not $webOk -or -not $apiOk) {
    throw @"
无法访问 GitHub，发布中止。
请检查：能否在浏览器打开 https://github.com；是否被防火墙/DNS 污染/代理拦截。
可用环境变量 HTTPS_PROXY 指向可用代理后重试，例如：
    `$env:HTTPS_PROXY='http://127.0.0.1:7890'
"@
}

Write-Host "==> 检查 gh 登录状态"
$auth = Invoke-Native -FilePath $gh -Arguments @("auth", "status")
Write-Host $auth.Output
if ($auth.Code -ne 0) {
    throw "gh 未登录或 token 失效。请先执行：gh auth login（或 gh auth refresh -h github.com）"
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

$fullName = "$Owner/$Repo"
Write-Host "==> 检查远端仓库 $fullName"
$view = Invoke-Native -FilePath $gh -Arguments @("repo", "view", $fullName, "--json", "name")
if ($view.Code -ne 0) {
    Write-Host "    仓库不存在，开始创建（$Visibility）"
    $create = Invoke-Native -FilePath $gh -Arguments @(
        "repo", "create", $fullName, "--$Visibility", "--source", ".", "--remote", "origin", "--push"
    )
    Write-Host $create.Output
    if ($create.Code -ne 0) { throw "创建仓库失败" }
} else {
    Write-Host "    仓库已存在，改为推送到 origin"
    $remotes = Invoke-Native -FilePath "git" -Arguments @("remote")
    if (-not ($remotes.Output -split "`n" | ForEach-Object { $_.Trim() } | Where-Object { $_ -eq "origin" })) {
        $add = Invoke-Native -FilePath "git" -Arguments @("remote", "add", "origin", "https://github.com/$fullName.git")
        Write-Host $add.Output
    }
    $push = Invoke-Native -FilePath "git" -Arguments @("push", "-u", "origin", "main")
    Write-Host $push.Output
    if ($push.Code -ne 0) { throw "推送 main 失败" }
}

Write-Host "==> 推送标签 $Tag"
$null = Invoke-Native -FilePath "git" -Arguments @("tag", "-f", "-a", $Tag, "-m", "RustMail $Tag")
$tagPush = Invoke-Native -FilePath "git" -Arguments @("push", "-f", "origin", $Tag)
Write-Host $tagPush.Output
if ($tagPush.Code -ne 0) { throw "推送标签失败" }

Write-Host "==> 准备 Release 资产"
$title = "RustMail $Tag · Windows x64"
$notes = Join-Path $root "dist\RELEASE_NOTES.md"
$notesText = @"
Rust 邮件客户端：egui 桌面界面 + CLI + MCP stdio 服务器，共用一套 IMAP/SMTP 实现，内置演示服务器。

- 桌面界面：三栏布局、中文界面、写信/设置视图、附件保存、暗色主题
- 收信：IMAP（隐式 TLS / STARTTLS / 明文），列表、正文懒加载、已读、删除、主题搜索、本地缓存
- 发信：自实现 SMTP（AUTH PLAIN/LOGIN），发送后自动归档到「已发送」
- MCP：10 个工具，支持 --read-only 与 send_message --dry_run
- 演示模式：``--demo`` 内置 mock IMAP/SMTP，离线即可体验完整收发

## 下载

- **安装版（推荐）**：``RustMail-$version-setup.exe``，简体中文安装向导，双击安装到当前用户（无需管理员），
  自带开始菜单快捷方式与卸载器；卸载不会删除 ``%APPDATA%\rustmail`` 里的账户配置。
- **便携版**：``rustmail-$version-windows-x64.zip``，解压后直接运行 ``rustmail-gui.exe``。

界面版以 Windows GUI 子系统启动，双击后**不会出现控制台黑窗口**；启动失败会弹出原生错误提示。

安装后（或解压后）：
    rustmail-gui.exe --demo        # 直接体验演示模式
    rustmail.exe accounts add      # 添加真实账户（密码用 DPAPI 加密）

校验和见 SHA256SUMS.txt 与 Release 资产摘要。
"@
# 用无 BOM 的 UTF-8 写出，避免 Release 正文开头出现不可见的 BOM 字符
[System.IO.File]::WriteAllText($notes, $notesText, (New-Object System.Text.UTF8Encoding($false)))

$assets = @($zip)
$setup = Join-Path $root "dist\RustMail-$version-setup.exe"
if (Test-Path $setup) {
    $assets += $setup
} else {
    Write-Host "    未找到安装包 dist\RustMail-$version-setup.exe，只上传 zip"
}

$existing = Invoke-Native -FilePath $gh -Arguments @("release", "view", $Tag, "--repo", $fullName)
if ($existing.Code -eq 0) {
    Write-Host "    Release $Tag 已存在，上传/覆盖资产"
    foreach ($asset in $assets) {
        $upload = Invoke-Native -FilePath $gh -Arguments @("release", "upload", $Tag, $asset, "--repo", $fullName, "--clobber")
        Write-Host $upload.Output
        if ($upload.Code -ne 0) { throw "上传资产失败：$asset" }
    }
    $edit = Invoke-Native -FilePath $gh -Arguments @("release", "edit", $Tag, "--repo", $fullName, "--title", $title, "--notes-file", $notes)
    Write-Host $edit.Output
    if ($edit.Code -ne 0) { throw "更新 Release 说明失败" }
} else {
    $createArgs = @("release", "create", $Tag) + $assets + @("--title", $title, "--notes-file", $notes)
    $release = Invoke-Native -FilePath $gh -Arguments $createArgs
    Write-Host $release.Output
    if ($release.Code -ne 0) { throw "创建 Release 失败" }
}

Write-Host ""
Write-Host "发布完成："
$url = Invoke-Native -FilePath $gh -Arguments @("release", "view", $Tag, "--repo", $fullName, "--json", "url", "--jq", ".url")
Write-Host $url.Output
