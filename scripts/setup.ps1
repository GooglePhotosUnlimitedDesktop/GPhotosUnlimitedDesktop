# Checks what a build needs and says how to get what is missing.
# Installs nothing on its own.
$ErrorActionPreference = 'Stop'
$missing = 0

function Test-Tool([string]$Name, [string]$Hint) {
    $found = Get-Command $Name -ErrorAction SilentlyContinue
    if ($found) { Write-Host "ok       $Name  ($($found.Source))" }
    else { Write-Host "missing  $Name  -> $Hint"; $script:missing++ }
}

Test-Tool 'cargo' 'Install Rust from https://rustup.rs'
Test-Tool 'rustc' 'Install Rust from https://rustup.rs'
Test-Tool 'git' 'Install Git from https://git-scm.com'
Test-Tool 'cmake' 'winget install Kitware.CMake'

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$tools = if (Test-Path $vswhere) {
    & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
if ($tools) { Write-Host "ok       C++ build tools  ($tools)" }
else {
    Write-Host 'missing  C++ build tools  -> Install "Desktop development with C++" from Visual Studio Build Tools'
    $missing++
}

if ($missing -gt 0) { Write-Host "$missing item(s) missing."; exit 1 }
Push-Location (Split-Path $PSScriptRoot)
try { cargo fetch --locked; exit $LASTEXITCODE } finally { Pop-Location }
