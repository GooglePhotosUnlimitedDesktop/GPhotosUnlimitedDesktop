<#
Downloads the Material Symbols listed in crates/desktop-ui/assets/icons/map.txt
from Google's repository (Apache License 2.0). Only needed after editing the
list; the files are part of this repository.
#>
$ErrorActionPreference = 'Stop'
$folder = Join-Path $PSScriptRoot '../crates/desktop-ui/assets/icons'
$source = 'https://raw.githubusercontent.com/google/material-design-icons/master/symbols/web'
$names = Get-Content (Join-Path $folder 'map.txt') | Where-Object { $_ -and $_ -notmatch '^#' } | ForEach-Object { ($_ -split '\s+')[1] } | Sort-Object -Unique
$names | ForEach-Object -ThrottleLimit 8 -Parallel {
    $name, $fill = $_ -split ':'
    $file = if ($fill) { "${name}_fill1_24px.svg" } else { "${name}_24px.svg" }
    $target = if ($fill) { "$name-fill.svg" } else { "$name.svg" }
    $text = (Invoke-WebRequest "$using:source/$name/materialsymbolsrounded/$file" -MaximumRetryCount 2).Content
    if ($text -isnot [string]) { $text = [Text.Encoding]::UTF8.GetString($text) }
    if ($text -notmatch '^<svg [^>]*>(<path [^>]*/>)+</svg>\s*$') { throw "$name is not a plain icon" }
    [IO.File]::WriteAllText((Join-Path $using:folder $target), $text.Trim() + "`n")
}
"$($names.Count) icons"
