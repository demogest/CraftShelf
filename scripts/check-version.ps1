param(
    [string]$ExpectedTag = ""
)

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

$repoRoot = Get-CraftShelfRepoRoot

Push-Location $repoRoot
try {
    $pkg = Get-Content -LiteralPath "package.json" -Raw | ConvertFrom-Json
    $lock = Get-Content -LiteralPath "package-lock.json" -Raw | ConvertFrom-Json -AsHashtable
    $tauri = Get-Content -LiteralPath "src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json

    $rawMeta = cargo metadata --locked --no-deps --format-version 1 --manifest-path src-tauri/Cargo.toml
    if ($LASTEXITCODE -ne 0) {
        throw "cargo metadata 执行失败，退出码 $LASTEXITCODE"
    }
    $meta = $rawMeta | ConvertFrom-Json
    $rustPkg = $meta.packages | Where-Object { $_.name -eq "craftshelf" } | Select-Object -First 1
    if (-not $rustPkg) {
        throw "未在 src-tauri/Cargo.toml 中找到 craftshelf 包"
    }

    $version = [string]$pkg.version
    if ($version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
        throw "package.json 版本号格式非法: $version"
    }

    $lockVersion = [string]$lock["version"]
    $lockRootVersion = [string]$lock["packages"][""]["version"]
    $mismatches = @()
    if ($version -cne [string]$tauri.version) { $mismatches += "src-tauri/tauri.conf.json=$($tauri.version)" }
    if ($version -cne [string]$rustPkg.version) { $mismatches += "src-tauri/Cargo.toml=$($rustPkg.version)" }
    if ($version -cne $lockVersion) { $mismatches += "package-lock.json(version)=$lockVersion" }
    if ($version -cne $lockRootVersion) { $mismatches += "package-lock.json(packages.''.version)=$lockRootVersion" }

    if ($mismatches.Count -gt 0) {
        throw "版本号不一致！package.json=$version，差异项：$($mismatches -join ', ')"
    }

    if (-not [string]::IsNullOrWhiteSpace($ExpectedTag)) {
        $expected = "v$version"
        if ($ExpectedTag -cne $expected) {
            throw "发布标签不匹配！期望 $expected，实际 $ExpectedTag"
        }
    }

    if (-not [string]::IsNullOrWhiteSpace($env:GITHUB_OUTPUT)) {
        "version=$version" | Out-File -FilePath $env:GITHUB_OUTPUT -Encoding utf8 -Append
    }

    Write-Host "版本一致性校验通过: v$version" -ForegroundColor Green
} finally {
    Pop-Location
}
