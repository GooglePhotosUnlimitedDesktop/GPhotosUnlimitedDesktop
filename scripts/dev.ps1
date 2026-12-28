# Builds and starts a development build.
#   .\scripts\dev.ps1            the application
#   .\scripts\dev.ps1 -Demo      with simulated accounts and no network
#   .\scripts\dev.ps1 -Demo library dark pt
param([switch]$Demo, [Parameter(ValueFromRemainingArguments)][string[]]$Arguments)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot)
try {
    if ($Demo) { cargo run -p desktop-ui --example demo -- @Arguments }
    else { cargo run -p desktop-ui -- @Arguments }
    exit $LASTEXITCODE
}
finally { Pop-Location }
