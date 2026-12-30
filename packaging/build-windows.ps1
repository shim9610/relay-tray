# Windows 설치 파일을 만든다. 필요한 것: Rust, Python, Inno Setup 6
param([string[]]$Define = @())
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

function Invoke-Step([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "실패 (코드 $LASTEXITCODE): $Command" }
}

$version = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^version = "(.+?)"').Groups[1].Value
$iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6이 필요합니다: https://jrsoftware.org/isinfo.php' }

New-Item -ItemType Directory -Force target\installer | Out-Null
Invoke-Step { cargo build --release --locked }
Invoke-Step { python tools/third_party.py x86_64-pc-windows-msvc target/installer/THIRD-PARTY-LICENSES.txt }
# powershell -File로 넘기면 쉼표 목록이 한 문자열로 들어오므로 직접 나눈다.
$options = @("/DAppVersion=$version") + ($Define -split ',' | Where-Object { $_ } | ForEach-Object { "/D$_" })
Invoke-Step { & $iscc /Qp @options packaging\windows.iss }
Get-ChildItem target\installer\*-setup.exe | Select-Object Name, Length
