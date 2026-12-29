# Packs the release build as a ZIP that keeps its data next to itself, and
# writes its SHA-256.
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not $SkipBuild) {
    & (Join-Path $PSScriptRoot 'build-release.ps1')
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$version = [regex]::Match((Get-Content -Raw (Join-Path $root 'Cargo.toml')), '(?m)^version = "([^"]+)"').Groups[1].Value
$name = "GPhotosUnlimitedDesktop-$version-windows-x64-portable"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $root 'target\release\GPhotosUnlimitedDesktop.exe') $stage
foreach ($file in 'LICENSE', 'THIRD_PARTY_NOTICES.md', 'THIRD_PARTY_LICENSES.txt', 'README.md') { Copy-Item (Join-Path $root $file) $stage }
# Its presence makes the application use the folder "data" beside it.
New-Item -ItemType File (Join-Path $stage 'portable') | Out-Null
$archive = "$stage.zip"
if (Test-Path $archive) { Remove-Item $archive }
Compress-Archive -Path $stage -DestinationPath $archive
$hash = (Get-FileHash -Algorithm SHA256 $archive).Hash.ToLower()
# Unix line ending, so that sha256sum can read it.
"$hash  $name.zip" + "`n" | Set-Content -NoNewline -Encoding ascii "$archive.sha256"
Write-Host "$archive`n$hash"
