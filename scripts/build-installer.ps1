# 构建 RustMail 的 Windows 安装包（Inno Setup 6）
#
# 前置条件：
#   - 已安装 Inno Setup 6（winget install JRSoftware.InnoSetup）
#     或把 ISCC.exe 放到 PATH / 设置 $env:ISCC
#   - target\release 下已有三个 exe（脚本会在缺失时自动构建）
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-installer.ps1
#   ... -Version 0.1.1
#
# 产物：dist\RustMail-<版本>-setup.exe

param(
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
}

$isccCandidates = @(
    $env:ISCC,
    (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
    (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
    (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe")
) | Where-Object { $_ -and (Test-Path $_) }

if (-not $isccCandidates) {
    $command = Get-Command iscc -ErrorAction SilentlyContinue
    if ($command) { $isccCandidates = @($command.Source) }
}
if (-not $isccCandidates) {
    throw "找不到 ISCC.exe（Inno Setup 6）。请先安装：winget install JRSoftware.InnoSetup"
}
$iscc = @($isccCandidates)[0]
Write-Host "==> 使用 ISCC: $iscc"

$missing = @("rustmail.exe", "rustmail-gui.exe", "rustmail-mcp.exe") | Where-Object {
    -not (Test-Path (Join-Path $root "target\release\$_"))
}
if ($missing) {
    Write-Host "==> target\release 缺少 exe，先构建 release"
    & cargo build --offline --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build 失败" }
}

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$setup = Join-Path $dist "RustMail-$Version-setup.exe"
if (Test-Path $setup) { Remove-Item $setup -Force }

Write-Host "==> 编译安装包（版本 $Version）"
& $iscc "/DAppVersion=$Version" (Join-Path $root "installer\rustmail.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC 编译失败（退出码 $LASTEXITCODE）" }
if (-not (Test-Path $setup)) { throw "没有生成预期的安装包：$setup" }

$size = [math]::Round((Get-Item $setup).Length / 1MB, 1)
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
Write-Host ""
Write-Host "安装包完成："
Write-Host "  文件：dist\RustMail-$Version-setup.exe（$size MB）"
Write-Host "  校验：$hash"
