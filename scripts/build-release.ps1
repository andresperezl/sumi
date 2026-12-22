# Builds the Windows release of the committed state (HEAD) into DIR (default dist/): the zip install.ps1
# unpacks, and its line in SHA256SUMS. Needs git, Rust (MSVC) and Windows PowerShell or PowerShell 7.
# Usage: scripts/build-release.ps1 [DIR]   (scripts/build-release.sh windows [DIR] calls it)
#
# The C runtime is linked in, so the binaries start on a Windows 10 or 11 x64 machine without the
# Visual C++ redistributable.
param([string]$Out = 'dist')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem

New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repo
if (git status --porcelain) { [Console]::Error.WriteLine('note: uncommitted changes are not in this release') }
$version = (git show HEAD:Cargo.toml | Select-String -Pattern '^version = "(.*)"$' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'no version in Cargo.toml' }
$name = "sumi-$version-windows-x86_64"
$stamp = [DateTimeOffset]::FromUnixTimeSeconds([long](git log -1 --format=%ct)).UtcDateTime

$work = Join-Path ([IO.Path]::GetTempPath()) ("sumi-release-" + [guid]::NewGuid().ToString('N'))
try {
    $src = Join-Path $work 'src'
    $release = Join-Path $work $name
    New-Item -ItemType Directory $src, (Join-Path $release 'bin'), (Join-Path $release 'skills') | Out-Null
    git archive -o (Join-Path $work 'src.tar') HEAD
    if ($LASTEXITCODE) { throw 'git archive failed' }
    tar -xf (Join-Path $work 'src.tar') -C $src
    if ($LASTEXITCODE) { throw 'unpacking the source failed' }

    $env:CARGO_TARGET_DIR = Join-Path $work 'target'
    $env:CARGO_PROFILE_RELEASE_STRIP = 'debuginfo'
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    Push-Location $src
    try {
        cargo build --release --locked -p sumi-cli -p sumi-fc
        if ($LASTEXITCODE) { throw 'cargo build failed' }
        foreach ($exe in 'sumi', 'sumi-fc-list', 'sumi-fc-match') {
            Copy-Item (Join-Path $env:CARGO_TARGET_DIR "release\$exe.exe") (Join-Path $release 'bin')
        }
        Copy-Item -Recurse skills\sumi (Join-Path $release 'skills\sumi')
        $panel = New-Item -ItemType Directory (Join-Path $release 'opencode-panel')
        foreach ($p in 'package.json', 'README.md', 'src', 'gui') { Copy-Item -Recurse (Join-Path opencode-panel $p) $panel }
        Copy-Item LICENSE $release

        # The licences of everything compiled in.
        $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
        $text = New-Object System.Text.StringBuilder
        [void]$text.Append("sumi contains the following third-party software.`n`n==== linkedom and the packages bundled with it`n`n")
        [void]$text.Append((Get-Content -Raw crates\sumi-script\vendor\LICENSE.linkedom))
        [void]$text.Append((Get-Content -Raw crates\sumi-script\vendor\LICENSE.bundled))
        $tree = cargo tree --locked -p sumi-cli -p sumi-fc -e normal --prefix none --target x86_64-pc-windows-msvc -f '{p}|{l}'
        if ($LASTEXITCODE) { throw 'cargo tree failed' }
        foreach ($line in ($tree | Sort-Object -Unique -CaseSensitive)) {
            $package, $license = $line -split '\|', 2
            if ($package -like 'sumi-*') { continue }
            $parts = $package -split ' '
            $crate = $parts[0] + '-' + ($parts[1] -replace '^v', '')
            [void]$text.Append("`n==== $crate ($license)`n")
            $dirs = Get-ChildItem (Join-Path $cargoHome 'registry\src\*') -Directory | ForEach-Object { Join-Path $_.FullName $crate } | Where-Object { Test-Path $_ }
            foreach ($dir in $dirs) {
                Get-ChildItem $dir -Recurse -File |
                    Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE)' } |
                    Sort-Object FullName |
                    ForEach-Object { [void]$text.Append("`n" + (Get-Content -Raw $_.FullName)) }
            }
        }
        [IO.File]::WriteAllText((Join-Path $release 'THIRD-PARTY-LICENSES'), $text.ToString().Replace("`r`n", "`n"), (New-Object System.Text.UTF8Encoding $false))
    } finally {
        Pop-Location
    }

    # Everything the binaries import must be a system library.
    $names = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes((Join-Path $release 'bin\sumi.exe')))
    if ($names -match '(?i)vcruntime\d*\.dll|msvcp\d*\.dll') { throw 'the binary needs the Visual C++ runtime' }

    Get-ChildItem $Out -Filter 'sumi-*-windows-x86_64.zip' | Remove-Item
    $zip = Join-Path $Out "$name.zip"
    $archive = [IO.Compression.ZipFile]::Open($zip, 'Create')
    try {
        $files = Get-ChildItem $release -Recurse -File | Sort-Object { $_.FullName.Substring($work.Length + 1).Replace('\', '/') } -CaseSensitive
        foreach ($file in $files) {
            $entry = $file.FullName.Substring($work.Length + 1).Replace('\', '/')
            $e = $archive.CreateEntry($entry, [IO.Compression.CompressionLevel]::Optimal)
            $e.LastWriteTime = $stamp
            $in = [IO.File]::OpenRead($file.FullName)
            $outStream = $e.Open()
            try { $in.CopyTo($outStream) } finally { $outStream.Dispose(); $in.Dispose() }
        }
    } finally {
        $archive.Dispose()
    }

    # SHA256SUMS keeps the lines of the other platforms, in the form sha256sum writes.
    $sums = Join-Path $Out 'SHA256SUMS'
    $lines = @()
    if (Test-Path $sums) { $lines = @(Get-Content $sums | Where-Object { $_ -and $_ -notmatch '-windows-x86_64\.zip$' }) }
    $hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
    $lines = @($lines) + "$hash  $name.zip" | Sort-Object { $_.Substring(66) } -CaseSensitive
    [IO.File]::WriteAllText($sums, (($lines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding $false))
    '{0} ({1:N1} MB)' -f $zip, ((Get-Item $zip).Length / 1MB)
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
