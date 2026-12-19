$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

$repoRoot = Get-CraftShelfRepoRoot
Import-CraftShelfLocalEnv
Assert-CraftShelfBuildConfig
Initialize-CraftShelfBuildEnv

Push-Location $repoRoot
try {
    npm run tauri dev
    if ($LASTEXITCODE -ne 0) {
        throw "开发模式退出失败，退出码 $LASTEXITCODE"
    }
} finally {
    Pop-Location
}
