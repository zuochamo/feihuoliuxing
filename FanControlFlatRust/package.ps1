param(
    [string]$Notes = "修复已知问题并优化体验。",
    [string]$UpdateSource = "Z:\C软件整理\feihuoliuxing",
    [switch]$NoPublish
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $Root

$versionFilePath = Join-Path $Root "VERSION"
if (Test-Path $versionFilePath) {
    $Version = ([System.IO.File]::ReadAllText($versionFilePath, [System.Text.Encoding]::UTF8)).Trim()
} else {
    $cargoTomlPath = Join-Path $Root "Cargo.toml"
    $cargoToml = [System.IO.File]::ReadAllText($cargoTomlPath, [System.Text.Encoding]::UTF8)
    if ($cargoToml -notmatch '(?m)^\s*version\s*=\s*"([^"]+)"') {
        throw "无法从 VERSION 或 Cargo.toml 读取版本号"
    }
    $Version = $Matches[1]
}
if ([string]::IsNullOrWhiteSpace($Version)) {
    throw "版本号为空"
}
Write-Host "当前版本: $Version"

$appRcPath = Join-Path $Root "resources\app.rc"
if (Test-Path $appRcPath) {
    $appRc = [System.IO.File]::ReadAllText($appRcPath, [System.Text.Encoding]::UTF8)
    if ($appRc -notmatch [regex]::Escape($Version)) {
        Write-Warning "resources\app.rc 中的版本号与 VERSION ($Version) 不一致，请同步修改。"
    }
}

& cargo build --release
if ($LASTEXITCODE -ne 0) {
    throw "应用编译失败"
}

$payload = Join-Path $Root "target\release\FeiHuoLiuXing.exe"
if (-not (Test-Path $payload)) {
    throw "找不到编译产物: $payload"
}

$env:FHLX_PAYLOAD_EXE = $payload
$installerManifest = Join-Path $Root "installer\Cargo.toml"
$installerTarget = Join-Path $Root "target\installer"
& cargo build --release --manifest-path $installerManifest --target-dir $installerTarget
if ($LASTEXITCODE -ne 0) {
    throw "安装程序编译失败"
}

$setupBuilt = Join-Path $installerTarget "release\FeiHuoLiuXingSetup.exe"
if (-not (Test-Path $setupBuilt)) {
    throw "找不到安装程序产物: $setupBuilt"
}

$dist = Join-Path $Root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
$setupName = "FeiHuoLiuXing_Setup_$Version.exe"
$setupPath = Join-Path $dist $setupName
Copy-Item -Force $setupBuilt $setupPath

$manifest = [ordered]@{
    version = $Version
    file    = $setupName
    notes   = $Notes
} | ConvertTo-Json -Depth 3
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$manifestPath = Join-Path $dist "update.json"
[System.IO.File]::WriteAllText($manifestPath, $manifest, $utf8NoBom)

Write-Host "已生成安装包: $setupPath"
Write-Host "已生成更新清单: $manifestPath"

if (-not $NoPublish) {
    if (-not (Test-Path $UpdateSource)) {
        New-Item -ItemType Directory -Force -Path $UpdateSource | Out-Null
    }
    Get-ChildItem -Path $UpdateSource -Filter "FeiHuoLiuXing_Setup_*.exe" -File -ErrorAction SilentlyContinue |
        Remove-Item -Force -ErrorAction SilentlyContinue
    Copy-Item -Force $setupPath (Join-Path $UpdateSource $setupName)
    [System.IO.File]::WriteAllText((Join-Path $UpdateSource "update.json"), $manifest, $utf8NoBom)
    Write-Host "已发布到更新源: $UpdateSource"
}
