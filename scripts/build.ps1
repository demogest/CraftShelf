$ErrorActionPreference = "Stop"

$msvcRoot = "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC"
$msvcVer = Get-ChildItem $msvcRoot -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1
$xwin = "$env:LOCALAPPDATA\winsdk-xwin"
$sdkBin = "C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64"
$xwinBin = "$xwin\tools\Windows Kits\10\bin\10.0.26100.0\x64"

if ($msvcVer) {
    $msvc = $msvcVer.FullName
    $env:PATH = "$msvc\bin\Hostx64\x64;$xwinBin;$sdkBin;$env:PATH"
    $libParts = @("$msvc\lib\x64")
    $incParts = @("$msvc\include")
    if (Test-Path "$xwin\sdk\lib\um\x64\kernel32.lib") {
        $libParts += "$xwin\crt\lib\x64", "$xwin\sdk\lib\um\x64", "$xwin\sdk\lib\ucrt\x64"
        $incParts += "$xwin\crt\include", "$xwin\sdk\include\ucrt", "$xwin\sdk\include\um", "$xwin\sdk\include\shared", "$xwin\sdk\include\winrt"
    }
    $env:LIB = ($libParts -join ";") + $(if ($env:LIB) { ";$env:LIB" } else { "" })
    $env:INCLUDE = ($incParts -join ";") + $(if ($env:INCLUDE) { ";$env:INCLUDE" } else { "" })
}

Push-Location (Join-Path $PSScriptRoot "..")
try {
    npm run tauri build -- --no-bundle
    if ($LASTEXITCODE -ne 0) {
        throw "编译失败，退出码 $LASTEXITCODE"
    }
    $exe = Join-Path $PWD "src-tauri\target\release\craftshelf.exe"
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        throw "未生成可执行文件 $exe"
    }
    Write-Host "`n编译完成！可执行文件位于 $exe" -ForegroundColor Green
} finally {
    Pop-Location
}
