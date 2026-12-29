# Installs the package of `dist` for the current user, starts the program and
# updates it the way the program itself does. It leaves the program installed:
# meant for the CI, not for a computer in use.
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This installs the program and ends it. Run it only in the CI.' }
$root = Split-Path $PSScriptRoot
$setup = Get-ChildItem (Join-Path $root 'dist\*-setup.exe') | Select-Object -First 1
$program = Join-Path $env:LOCALAPPDATA 'Programs\GPhotosUnlimitedDesktop\GPhotosUnlimitedDesktop.exe'

function Install-Package([string[]]$Options) {
    $done = Start-Process $setup.FullName -ArgumentList (@('/SILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $Options) -PassThru
    if (-not $done.WaitForExit(180000)) { throw 'The installer did not end' }
    if ($done.ExitCode -ne 0) { throw "The installer ended with $($done.ExitCode)" }
}

Install-Package @()
if (-not (Test-Path $program)) { throw "Not installed: $program" }
if (-not (Test-Path (Join-Path (Split-Path $program) 'unins000.exe'))) { throw 'The program would not know that it was installed' }

# Keeps the file in use for a while, as a program that is still closing.
$running = Start-Process $program -PassThru
Start-Sleep -Seconds 5
if ($running.HasExited) { throw 'The program did not stay open' }
$ending = Start-Job { param($id) Start-Sleep -Seconds 8; Stop-Process -Id $id } -ArgumentList $running.Id
$start = Get-Date
Install-Package @('/UPDATE=1')
$took = ((Get-Date) - $start).TotalSeconds
Receive-Job -Wait $ending
if ($took -lt 7) { throw "The installer did not wait for the program: $took s" }
Start-Sleep -Seconds 5
$again = Get-CimInstance Win32_Process -Filter "Name = 'GPhotosUnlimitedDesktop.exe'"
if (-not $again) { throw 'The program was not opened again' }
if ($again.CommandLine -notmatch '--updated') { throw "Opened in another way: $($again.CommandLine)" }
Write-Host "Installed, updated in $([int]$took) s and opened again."
Stop-Process -Id $again.ProcessId
