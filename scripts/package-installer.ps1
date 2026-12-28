# Builds the installer with Inno Setup 6 (https://jrsoftware.org/isinfo.php)
# and writes its SHA-256.
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$compiler = (Get-Command 'iscc' -ErrorAction SilentlyContinue).Source
if (-not $compiler) {
    $compiler = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" |
        Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $compiler) { Write-Error 'Inno Setup 6 was not found. Install it with: winget install JRSoftware.InnoSetup' }
if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot 'build-release.ps1')
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$version = [regex]::Match((Get-Content -Raw (Join-Path $root 'Cargo.toml')), '(?m)^version = "([^"]+)"').Groups[1].Value
& $compiler "/DAppVersion=$version" (Join-Path $root 'packaging\installer.iss')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$setup = Join-Path $root "dist\GPhotosUnlimitedDesktop-$version-windows-x64-setup.exe"
$hash = (Get-FileHash -Algorithm SHA256 $setup).Hash.ToLower()
# Unix line ending, so that sha256sum can read it.
"$hash  $(Split-Path -Leaf $setup)" + "`n" | Set-Content -NoNewline -Encoding ascii "$setup.sha256"
Write-Host "$setup`n$hash"
