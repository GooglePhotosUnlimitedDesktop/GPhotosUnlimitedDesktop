# Builds the optimized executable.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot)
try {
    cargo build --release --locked -p desktop-ui
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Get-Item 'target\release\GPhotosUnlimitedDesktop.exe' | Select-Object FullName, Length
}
finally { Pop-Location }
