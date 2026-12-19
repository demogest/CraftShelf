param(
    [switch]$Bundle,
    [string]$Bundles = "nsis",
    [switch]$Portable,
    [switch]$Locked
)

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

$repoRoot = Get-CraftShelfRepoRoot
Import-CraftShelfLocalEnv
Assert-CraftShelfBuildConfig
Initialize-CraftShelfBuildEnv

Push-Location $repoRoot
try {
    $tauriArgs = @("run", "tauri", "--", "build")
    if ($Bundle) {
        $tauriArgs += @("--bundles", $Bundles)
    } else {
        $tauriArgs += "--no-bundle"
    }
    if ($Locked) {
        $tauriArgs += @("--", "--locked")
    }

    & npm @tauriArgs
    if ($LASTEXITCODE -ne 0) {
        throw "编译失败，退出码 $LASTEXITCODE"
    }

    $exe = Join-Path $repoRoot "src-tauri\target\release\craftshelf.exe"
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw "未生成可执行文件 $exe"
    }
    Write-Host "`n编译完成！可执行文件位于 $exe" -ForegroundColor Green

    if ($Portable) {
        & (Join-Path $PSScriptRoot "package-portable.ps1") -ExePath $exe
        if ($LASTEXITCODE -ne 0) {
            throw "便携版打包失败，退出码 $LASTEXITCODE"
        }
    }
} finally {
    Pop-Location
}
