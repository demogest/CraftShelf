$ErrorActionPreference = "Stop"

function Get-CraftShelfRepoRoot {
    return (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "..")).Path
}

function Import-CraftShelfLocalEnv {
    if ($env:CI -in @("1", "true", "TRUE") -or $env:GITHUB_ACTIONS -eq "true") {
        return
    }

    $localEnv = Join-Path $PSScriptRoot ".env.local.ps1"
    if (-not (Test-Path -LiteralPath $localEnv -PathType Leaf)) {
        return
    }

    # Preserve any explicit environment variables passed by the caller.
    $overrideKeys = @(
        "CRAFTSHELF_MS_AUTH_ENABLED",
        "CRAFTSHELF_MS_CLIENT_ID",
        "CRAFTSHELF_UPDATER_PUBLIC_KEY",
        "CRAFTSHELF_UPDATER_REPO",
        "CRAFTSHELF_MSVC_ROOT",
        "CRAFTSHELF_WINDOWS_SDK_VERSION",
        "CRAFTSHELF_XWIN_ROOT"
    )
    $preserved = @{}
    foreach ($key in $overrideKeys) {
        $existing = [Environment]::GetEnvironmentVariable($key, "Process")
        if (-not [string]::IsNullOrWhiteSpace($existing)) {
            $preserved[$key] = $existing
        }
    }

    . $localEnv

    foreach ($entry in $preserved.GetEnumerator()) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, "Process")
    }
}

function Assert-CraftShelfBuildConfig {
    $clientId = $env:CRAFTSHELF_MS_CLIENT_ID
    if (-not [string]::IsNullOrWhiteSpace($clientId)) {
        $trimmed = $clientId.Trim()
        if ($trimmed -notmatch '^[0-9a-fA-F]{8}-([0-9a-fA-F]{4}-){3}[0-9a-fA-F]{12}$') {
            throw "CRAFTSHELF_MS_CLIENT_ID 格式无效，应为标准 UUID（例如 12345678-1234-1234-1234-1234567890ab）。"
        }
    }

    $updaterPubKey = $env:CRAFTSHELF_UPDATER_PUBLIC_KEY
    if (-not [string]::IsNullOrWhiteSpace($updaterPubKey)) {
        $trimmedPub = $updaterPubKey.Trim()
        try {
            $rawBytes = [Convert]::FromBase64String($trimmedPub)
        } catch {
            throw "CRAFTSHELF_UPDATER_PUBLIC_KEY 格式无效，应为 32 字节 Ed25519 公钥的 Base64 编码（44 字符）。"
        }
        if ($rawBytes.Length -ne 32) {
            throw "CRAFTSHELF_UPDATER_PUBLIC_KEY 解码长度无效（期望 32 字节，实际 $($rawBytes.Length) 字节）。"
        }
    }

    $updaterRepo = $env:CRAFTSHELF_UPDATER_REPO
    if (-not [string]::IsNullOrWhiteSpace($updaterRepo)) {
        $trimmedRepo = $updaterRepo.Trim().Trim('/')
        if ($trimmedRepo -notmatch '^[^/\s]+/[^/\s]+$') {
            throw "CRAFTSHELF_UPDATER_REPO 格式无效，应为 owner/repo（例如 demogest/CraftShelf）。"
        }
    }
}

function Resolve-CraftShelfMsvcRoot {
    if (-not [string]::IsNullOrWhiteSpace($env:CRAFTSHELF_MSVC_ROOT) -and (Test-Path -LiteralPath $env:CRAFTSHELF_MSVC_ROOT -PathType Container)) {
        return $env:CRAFTSHELF_MSVC_ROOT
    }

    $vswhereCandidates = @(
        (Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"),
        (Join-Path $env:ProgramFiles "Microsoft Visual Studio\Installer\vswhere.exe")
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) }

    foreach ($vswhere in $vswhereCandidates) {
        $installPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null
        if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($installPath)) {
            $candidate = Join-Path $installPath.Trim() "VC\Tools\MSVC"
            if (Test-Path -LiteralPath $candidate -PathType Container) {
                return $candidate
            }
        }
    }

    $fallbackPaths = @(
        "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC",
        "$env:ProgramFiles\Microsoft Visual Studio\2022\Community\VC\Tools\MSVC",
        "$env:ProgramFiles\Microsoft Visual Studio\2022\Professional\VC\Tools\MSVC",
        "$env:ProgramFiles\Microsoft Visual Studio\2022\Enterprise\VC\Tools\MSVC",
        "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2019\BuildTools\VC\Tools\MSVC"
    )
    foreach ($path in $fallbackPaths) {
        if ($path -and (Test-Path -LiteralPath $path -PathType Container)) {
            return $path
        }
    }

    return $null
}

function Sort-CraftShelfVersionDirs {
    param([System.IO.DirectoryInfo[]]$Dirs)
    return $Dirs | Sort-Object -Descending -Property @{
        Expression = {
            $parsed = $null
            if ([version]::TryParse($_.Name, [ref]$parsed)) { $parsed } else { [version]"0.0" }
        }
    }, Name
}

function Resolve-CraftShelfWindowsSdk {
    $kitsRoot = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10"
    $libRoot = Join-Path $kitsRoot "Lib"

    if (-not (Test-Path -LiteralPath $libRoot -PathType Container)) {
        return $null
    }

    $targetVer = $null
    if (-not [string]::IsNullOrWhiteSpace($env:CRAFTSHELF_WINDOWS_SDK_VERSION)) {
        $v = $env:CRAFTSHELF_WINDOWS_SDK_VERSION.Trim()
        if (Test-Path -LiteralPath (Join-Path $libRoot "$v\um\x64\kernel32.lib") -PathType Leaf) {
            $targetVer = $v
        }
    }

    if (-not $targetVer) {
        $detectedDirs = @(
            Get-ChildItem -LiteralPath $libRoot -Directory -ErrorAction SilentlyContinue |
                Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName "um\x64\kernel32.lib") -PathType Leaf }
        )
        $detected = Sort-CraftShelfVersionDirs -Dirs $detectedDirs | Select-Object -First 1
        if ($detected) {
            $targetVer = $detected.Name
        }
    }

    if (-not $targetVer) {
        return $null
    }

    return @{
        Version = $targetVer
        Bin     = Join-Path $kitsRoot "bin\$targetVer\x64"
        LibUm   = Join-Path $kitsRoot "Lib\$targetVer\um\x64"
        LibUcrt = Join-Path $kitsRoot "Lib\$targetVer\ucrt\x64"
        IncUcrt = Join-Path $kitsRoot "Include\$targetVer\ucrt"
        IncUm   = Join-Path $kitsRoot "Include\$targetVer\um"
        IncSh   = Join-Path $kitsRoot "Include\$targetVer\shared"
        IncRt   = Join-Path $kitsRoot "Include\$targetVer\winrt"
    }
}

function Initialize-CraftShelfBuildEnv {
    # Skip if Developer PowerShell / CI MSVC environment is already active.
    $hasCl = $null -ne (Get-Command cl.exe -ErrorAction SilentlyContinue)
    if (-not [string]::IsNullOrWhiteSpace($env:VCINSTALLDIR) -or ($hasCl -and -not [string]::IsNullOrWhiteSpace($env:LIB))) {
        return
    }

    $msvcRoot = Resolve-CraftShelfMsvcRoot
    if (-not $msvcRoot) {
        if (-not $hasCl) {
            Write-Warning "未自动探测到 MSVC 工具链。若构建失败，请安装 Visual Studio Build Tools (C++ 桌面开发) 或在 scripts/.env.local.ps1 中配置 CRAFTSHELF_MSVC_ROOT。"
        }
        return
    }

    $msvcDirs = @(Get-ChildItem -LiteralPath $msvcRoot -Directory -ErrorAction SilentlyContinue)
    $msvcVer = Sort-CraftShelfVersionDirs -Dirs $msvcDirs | Select-Object -First 1
    if (-not $msvcVer) {
        return
    }

    $msvc = $msvcVer.FullName
    $pathParts = @("$msvc\bin\Hostx64\x64")
    $libParts = @("$msvc\lib\x64")
    $incParts = @("$msvc\include")

    $sdk = Resolve-CraftShelfWindowsSdk
    $xwin = if (-not [string]::IsNullOrWhiteSpace($env:CRAFTSHELF_XWIN_ROOT)) {
        $env:CRAFTSHELF_XWIN_ROOT
    } else {
        Join-Path $env:LOCALAPPDATA "winsdk-xwin"
    }

    if ($sdk) {
        if (Test-Path -LiteralPath $sdk.Bin -PathType Container) { $pathParts += $sdk.Bin }
        $libParts += $sdk.LibUm, $sdk.LibUcrt
        $incParts += $sdk.IncUcrt, $sdk.IncUm, $sdk.IncSh, $sdk.IncRt
    } elseif ($xwin -and (Test-Path -LiteralPath (Join-Path $xwin "sdk\lib\um\x64\kernel32.lib") -PathType Leaf)) {
        $xwinKitsBinRoot = Join-Path $xwin "tools\Windows Kits\10\bin"
        if (Test-Path -LiteralPath $xwinKitsBinRoot -PathType Container) {
            $xwinBinVer = Get-ChildItem -LiteralPath $xwinKitsBinRoot -Directory -ErrorAction SilentlyContinue |
                Sort-Object Name -Descending |
                Select-Object -First 1
            if ($xwinBinVer) {
                $xwinBin = Join-Path $xwinBinVer.FullName "x64"
                if (Test-Path -LiteralPath $xwinBin -PathType Container) { $pathParts += $xwinBin }
            }
        }
        $libParts += "$xwin\crt\lib\x64", "$xwin\sdk\lib\um\x64", "$xwin\sdk\lib\ucrt\x64"
        $incParts += "$xwin\crt\include", "$xwin\sdk\include\ucrt", "$xwin\sdk\include\um", "$xwin\sdk\include\shared", "$xwin\sdk\include\winrt"
    }

    # Include any system Windows Kits bin folder as fallback for rc.exe / mt.exe
    $kitsBinRoot = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10\bin"
    if (Test-Path -LiteralPath $kitsBinRoot -PathType Container) {
        $latestKitBin = Get-ChildItem -LiteralPath $kitsBinRoot -Directory -ErrorAction SilentlyContinue |
            Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName "x64\rc.exe") -PathType Leaf } |
            Sort-Object Name -Descending |
            Select-Object -First 1
        if ($latestKitBin) {
            $kitX64 = Join-Path $latestKitBin.FullName "x64"
            if ($pathParts -notcontains $kitX64) { $pathParts += $kitX64 }
        }
    }

    $env:PATH = ($pathParts -join ";") + $(if ($env:PATH) { ";$env:PATH" } else { "" })
    $env:LIB = ($libParts -join ";") + $(if ($env:LIB) { ";$env:LIB" } else { "" })
    $env:INCLUDE = ($incParts -join ";") + $(if ($env:INCLUDE) { ";$env:INCLUDE" } else { "" })
}
