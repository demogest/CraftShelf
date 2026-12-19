param(
    [string]$ExePath = "",
    [string]$OutputDir = "",
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

$repoRoot = Get-CraftShelfRepoRoot

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $ExePath = Join-Path $repoRoot "src-tauri\target\release\craftshelf.exe"
}
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $repoRoot "dist-portable"
}
if ([string]::IsNullOrWhiteSpace($Version)) {
    $pkg = Get-Content -LiteralPath (Join-Path $repoRoot "package.json") -Raw | ConvertFrom-Json
    $Version = [string]$pkg.version
}

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "未找到可执行文件：$ExePath"
}

Add-Type -AssemblyName System.IO.Compression.FileSystem

$stageParent = Join-Path ([System.IO.Path]::GetTempPath()) ("craftshelf-portable-stage-" + [Guid]::NewGuid().ToString("N"))
$stageDir = Join-Path $stageParent "CraftShelf-Portable"

try {
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
    New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null

    # Whitelist-only staging: never copy runtime databases, caches, or local .minecraft folders.
    Copy-Item -LiteralPath $ExePath -Destination (Join-Path $stageDir "craftshelf.exe")

    [System.IO.File]::WriteAllText(
        (Join-Path $stageDir "craftshelf_data_dir.txt"),
        "PORTABLE",
        [System.Text.Encoding]::ASCII
    )

    $readmeLines = @(
        "CraftShelf Portable v$Version (Windows x64)",
        "============================================",
        "",
        "1. 解压本压缩包至任意可写目录后，直接双击 craftshelf.exe 启动。",
        "2. 同目录的 craftshelf_data_dir.txt（内容为 PORTABLE）会指示程序启用便携模式，",
        "   首次启动时将在同目录自动创建 CraftShelfData/ 保存数据库、模组仓库与托管 Java。",
        "3. 打包产物不包含任何个人账号、API Key 或本地数据库。"
    ) -join "`r`n"
    [System.IO.File]::WriteAllText(
        (Join-Path $stageDir "README-Portable.txt"),
        $readmeLines,
        (New-Object System.Text.UTF8Encoding($false))
    )

    $zipName = "CraftShelf-Portable-v$Version-win-x64.zip"
    $zipPath = Join-Path $OutputDir $zipName
    if (Test-Path -LiteralPath $zipPath -PathType Leaf) {
        Remove-Item -LiteralPath $zipPath -Force
    }

    Compress-Archive -LiteralPath $stageDir -DestinationPath $zipPath -CompressionLevel Optimal

    # Strict whitelist verification of the resulting ZIP archive
    $allowedEntries = @(
        "CraftShelf-Portable/craftshelf.exe",
        "CraftShelf-Portable/craftshelf_data_dir.txt",
        "CraftShelf-Portable/README-Portable.txt"
    ) | Sort-Object

    $archive = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
    try {
        $actualEntries = @(
            $archive.Entries |
                Where-Object { -not [string]::IsNullOrEmpty($_.Name) } |
                ForEach-Object { $_.FullName.Replace('\', '/') } |
                Sort-Object
        )
        $diff = Compare-Object -ReferenceObject $allowedEntries -DifferenceObject $actualEntries
        if ($actualEntries.Count -ne $allowedEntries.Count -or $diff) {
            throw "便携包白名单校验失败！实际内容：$($actualEntries -join ', ')"
        }
    } finally {
        $archive.Dispose()
    }

    $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "纯净便携包已生成并校验通过：$zipPath" -ForegroundColor Green
    Write-Host "SHA256: $hash"
} finally {
    if (Test-Path -LiteralPath $stageParent -PathType Container) {
        Remove-Item -LiteralPath $stageParent -Recurse -Force -ErrorAction SilentlyContinue
    }
}
