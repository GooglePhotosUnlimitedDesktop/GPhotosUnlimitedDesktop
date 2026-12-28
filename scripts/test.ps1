# Runs every check that CI runs.
$ErrorActionPreference = 'Stop'
$checks = @(
    @('fmt', '--all', '--', '--check'),
    @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings'),
    @('test', '--workspace', '--locked')
)
Push-Location (Split-Path $PSScriptRoot)
try {
    foreach ($check in $checks) {
        Write-Host "> cargo $($check -join ' ')"
        cargo @check
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
}
finally { Pop-Location }
