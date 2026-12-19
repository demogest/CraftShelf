$ErrorActionPreference = "Stop"

function Initialize-BuildEnv {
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
}

Initialize-BuildEnv
npm run tauri dev
