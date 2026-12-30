# Collects the license texts of every crate inside the executable into dist\THIRD-PARTY.txt.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$used = cargo tree --manifest-path "$root\Cargo.toml" --target x86_64-pc-windows-msvc -e normal --prefix none --format '{p}' |
    ForEach-Object { ($_ -split ' ')[0..1] -join ' ' } | Sort-Object -Unique
$packages = (cargo metadata --manifest-path "$root\Cargo.toml" --format-version 1 | ConvertFrom-Json).packages |
    Where-Object { $_.source -and $used -contains "$($_.name) v$($_.version)" } | Sort-Object name, version
$text = foreach ($package in $packages) {
    "=" * 78
    "$($package.name) $($package.version) | $($package.license) | $($package.repository)"
    $files = Get-ChildItem (Split-Path $package.manifest_path) -File |
        Where-Object Name -match '^(licen[sc]e|copying|copyright|notice|unlicense)'
    foreach ($file in $files) { "-" * 78; Get-Content $file.FullName -Raw -Encoding UTF8 }
}
New-Item -ItemType Directory -Force "$root\dist" | Out-Null
[IO.File]::WriteAllLines("$root\dist\THIRD-PARTY.txt", [string[]]$text)
"$($packages.Count) crates"
