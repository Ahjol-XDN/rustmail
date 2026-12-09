# 打包 RustMail 发布包（Windows x64）
#
# 用法：
#   pwsh -File scripts/package.ps1                 # 版本取 Cargo.toml
#   pwsh -File scripts/package.ps1 -Version 0.1.1  # 指定版本
#   pwsh -File scripts/package.ps1 -SkipInstaller  # 只打 zip，不构建安装包
#
# 产物：
#   dist/rustmail-<版本>-windows-x64.zip            便携版（三个 exe + 文档 + SHA256SUMS）
#   dist/RustMail-<版本>-setup.exe                  安装版（需要 Inno Setup 6）

param(
    [string]$Version = "",
    [string]$Target = "windows-x64",
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
}

Write-Host "==> 构建 release（$Version / $Target）"
& cargo build --offline --release
if ($LASTEXITCODE -ne 0) { throw "cargo build 失败" }

$distDir = Join-Path $root "dist"
$stage = Join-Path $distDir $Target
$zipName = "rustmail-$Version-$Target.zip"
$zipPath = Join-Path $distDir $zipName

if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage | Out-Null

Write-Host "==> 收集文件"
foreach ($exe in @("rustmail.exe", "rustmail-gui.exe", "rustmail-mcp.exe")) {
    Copy-Item (Join-Path $root "target\release\$exe") (Join-Path $stage $exe)
}
foreach ($doc in @("README.md", "config.example.toml", "LICENSE")) {
    Copy-Item (Join-Path $root $doc) (Join-Path $stage $doc)
}

$usage = @"
RustMail $Version ($Target)
=====================================

这是一个 Rust 写的邮件客户端：桌面 GUI + 命令行 + MCP 服务器。

直接体验（演示模式，无需任何账号，数据只在内存）：
  双击 rustmail-gui.exe 后加参数 --demo，或在 PowerShell 里：
    .\rustmail-gui.exe --demo

配置文件默认在 %APPDATA%\rustmail\config.toml，密码用 Windows DPAPI 加密保存。
添加真实账户（推荐，交互式）：
    .\rustmail.exe accounts add
    .\rustmail.exe accounts test --name <账户名>
然后正常启动界面：
    .\rustmail-gui.exe

命令行示例：
    .\rustmail.exe --demo folders --account demo
    .\rustmail.exe --demo list --account demo --limit 5
    .\rustmail.exe --demo send --account demo --to me@example.com --subject 你好 --body 测试

MCP（给 AI 代理用，stdio）：
    .\rustmail-mcp.exe --demo
    .\rustmail-mcp.exe --config "%APPDATA%\rustmail"

详细说明见 README.md；本包内附 SHA256SUMS.txt 校验和。
"@
Set-Content -Path (Join-Path $stage "使用说明.txt") -Value $usage -Encoding utf8

Write-Host "==> 生成 SHA256SUMS.txt"
$lines = Get-ChildItem $stage -File | Where-Object { $_.Name -ne "SHA256SUMS.txt" } | Sort-Object Name | ForEach-Object {
    $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
    "$hash  $($_.Name)"
}
Set-Content -Path (Join-Path $stage "SHA256SUMS.txt") -Value $lines -Encoding utf8

Write-Host "==> 压缩"
if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zipPath -CompressionLevel Optimal

$size = [math]::Round((Get-Item $zipPath).Length / 1MB, 1)
$zipHash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
Write-Host ""
Write-Host "打包完成："
Write-Host "  文件：dist\$zipName（$size MB）"
Write-Host "  校验：$zipHash"
Write-Host "  内容："
Get-ChildItem $stage -File | ForEach-Object { Write-Host ("    {0}  ({1:N0} 字节)" -f $_.Name, $_.Length) }

if (-not $SkipInstaller) {
    Write-Host ""
    Write-Host "==> 构建 Windows 安装包（需要 Inno Setup 6）"
    try {
        & (Join-Path $PSScriptRoot "build-installer.ps1") -Version $Version
        $setup = Join-Path $distDir "RustMail-$Version-setup.exe"
        if (Test-Path $setup) {
            $setupSize = [math]::Round((Get-Item $setup).Length / 1MB, 1)
            $setupHash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
            Write-Host "  安装包：dist\RustMail-$Version-setup.exe（$setupSize MB）"
            Write-Host "  校验：$setupHash"
        }
    } catch {
        Write-Warning ("跳过安装包构建：" + $_.Exception.Message)
    }
}