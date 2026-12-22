# Tests install.ps1 with a release built by scripts/build-release.ps1, in temporary directories: install,
# run, install again, update, refusals, uninstall. It needs GIMP 3.2 and Inkscape 1.4, and draws in each.
# It installs into a LOCALAPPDATA and a home of its own, and runs GIMP and Inkscape with your APPDATA and
# LOCALAPPDATA, then checks that the places where they and GTK keep their files are as they were. It
# changes your user PATH while it runs and puts it back.
# Usage: scripts/test-install.ps1 [DIR]   (DIR holds the archive and SHA256SUMS; default dist)
param([string]$Dist = 'dist')
$ErrorActionPreference = 'Stop'
$dist = (Resolve-Path $Dist).Path
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$powershell = (Get-Process -Id $PID).Path
$t = Join-Path ([IO.Path]::GetTempPath()) ('sumi-install-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory $t | Out-Null
# The archive is marked as downloaded from the web, as a browser leaves it; what is installed must not be.
$release = "$t\release"
New-Item -ItemType Directory $release | Out-Null
Copy-Item "$dist\*" $release
foreach ($zip in Get-ChildItem $release -Filter '*.zip') {
    Set-Content -LiteralPath $zip.FullName -Stream Zone.Identifier -Value "[ZoneTransfer]`r`nZoneId=3"
    if (-not (Get-Item -LiteralPath $zip.FullName -Stream Zone.Identifier -ErrorAction SilentlyContinue)) { throw 'could not mark the archive' }
}
$env:SUMI_RUNTIME_DIR = "$t\run"
$env:SUMI_RELEASE_URL = $release
Remove-Item Env:SUMI_PREFIX, Env:SUMI_INSTALL_VERSION -ErrorAction SilentlyContinue
$userHome = "$t\home"
New-Item -ItemType Directory $userHome, "$userHome\AppData\Local" | Out-Null
$env:USERPROFILE = $userHome
$env:HOME = $userHome
$realRoaming = $env:APPDATA
$realLocal = $env:LOCALAPPDATA
$fakeLocal = "$userHome\AppData\Local"
$prefix = "$fakeLocal\sumi"
$bin = "$prefix\current\bin"
$sumi = "$bin\sumi.exe"
$home_sumi = "$userHome\.sumi"
$real_home_sumi = Join-Path ([Environment]::GetFolderPath('UserProfile')) '.sumi'
$had_real_home_sumi = Test-Path $real_home_sumi

function Get-RawUserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try { [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) } finally { $key.Close() }
}
$pathBefore = Get-RawUserPath

function Fail($message) { throw "FAIL: $message" }
function Ok($message) { Write-Host "ok: $message" }

# What the programs keep in your real profile: the recent-files list and each program's own directory.
# The test leaves it as it found it.
function Get-ProfileState {
    $paths = "$realLocal\recently-used.xbel", "$realLocal\GIMP", "$realLocal\inkscape", "$realLocal\Inkscape",
        "$realRoaming\GIMP", "$realRoaming\inkscape", "$realRoaming\Inkscape", "$realRoaming\gtk-3.0", "$realLocal\sumi"
    # Anything new at the top of either directory counts too, apart from what Windows and other programs change all the time.
    foreach ($top in $realLocal, $realRoaming) {
        $names = Get-ChildItem -LiteralPath $top -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -notmatch '^(Temp|Microsoft|Packages|Programs|ConnectedDevices|PlaceholderTileLogoFolder|D3DSCache|NuGet|pip|npm.*|Google|Mozilla|Publishers|Comms|Diagnostics|VirtualStore|Low)$' } | ForEach-Object { $_.Name } | Sort-Object
        'top of {0}: {1}' -f $top, ($names -join ',')
    }
    foreach ($path in $paths) {
        $files = @(Get-ChildItem -LiteralPath $path -Recurse -Force -File -ErrorAction SilentlyContinue)
        if (-not $files -and (Test-Path -LiteralPath $path -PathType Leaf)) { $files = @(Get-Item -LiteralPath $path -Force) }
        $stamp = if ($files) { ($files | Measure-Object -Property LastWriteTimeUtc -Maximum).Maximum.Ticks } else { 0 }
        '{0}: {1}, {2} files, {3} bytes, {4}' -f $path, (Test-Path -LiteralPath $path), $files.Count, ($files | Measure-Object -Property Length -Sum).Sum, $stamp
    }
}

# Runs install.ps1 in a process of its own: its output as one string, and whether it succeeded.
function Install([string[]]$Arguments) {
    $ErrorActionPreference = 'Continue' # a refusal writes to stderr, which is not an error here
    $env:LOCALAPPDATA = $fakeLocal
    try {
        $out = & $powershell -NoProfile -ExecutionPolicy Bypass -File "$repo\install.ps1" @Arguments 2>&1 | ForEach-Object { "$_" }
        $script:installed = ($LASTEXITCODE -eq 0)
    } finally { $env:LOCALAPPDATA = $realLocal }
    ($out -join "`n")
}
function Refused([string]$words, [string[]]$Arguments) {
    # PowerShell 7 colours and wraps error text; the words are what count.
    $out = (Install $Arguments) -replace '\x1b\[[0-9;]*m', '' -replace '\s+', ' '
    if ($script:installed) { Fail "expected a refusal: $words" }
    if (-not $out.Contains($words)) { Fail "expected '$words', got: $out" }
}
function Sumi {
    $ErrorActionPreference = 'Continue'
    $out = & $sumi @args 2>&1 | ForEach-Object { "$_" }
    if ($LASTEXITCODE) { Fail "sumi $args failed: $($out -join "`n")" }
    $out -join "`n"
}
function Png-Size($path) {
    $b = [IO.File]::ReadAllBytes($path)
    if ($b.Length -lt 24 -or [BitConverter]::ToString($b, 0, 8) -ne '89-50-4E-47-0D-0A-1A-0A') { Fail "$path is not a PNG" }
    '{0}x{1}' -f (($b[16] * 16777216) + ($b[17] * 65536) + ($b[18] * 256) + $b[19]), (($b[20] * 16777216) + ($b[21] * 65536) + ($b[22] * 256) + $b[23])
}

$profileBefore = Get-ProfileState
try {
    $archive = (Get-ChildItem $release -Filter 'sumi-*-windows-x86_64.zip' | Select-Object -First 1).Name
    $version = $archive -replace '^sumi-', '' -replace '-windows-x86_64\.zip$', ''

    $out = Install @()
    if (-not $script:installed) { Fail "install failed: $out" }
    if ((Sumi --version) -ne "sumi $version") { Fail 'wrong version' }
    if (-not (Test-Path "$prefix\current\skills\sumi\SKILL.md")) { Fail 'no skill' }
    if (-not (Test-Path "$prefix\current\opencode-panel\gui\plugin.toml")) { Fail 'no OpenCode panel' }
    if ((Get-Item "$prefix\current\THIRD-PARTY-LICENSES").Length -eq 0) { Fail 'no licences' }
    foreach ($exe in 'sumi-fc-list.exe', 'sumi-fc-match.exe') { if (-not (Test-Path "$bin\$exe")) { Fail "no $exe" } }
    foreach ($exe in 'sumi.exe', 'sumi-fc-list.exe', 'sumi-fc-match.exe') {
        if (Get-Item -LiteralPath "$bin\$exe" -Stream Zone.Identifier -ErrorAction SilentlyContinue) { Fail "$exe is marked as downloaded from the web" }
    }
    if ((Get-Item "$prefix\current").LinkType -ne 'Junction') { Fail 'current is not a junction' }
    if (Test-Path $home_sumi) { Fail 'installing made ~\.sumi' }
    if (-not (Get-RawUserPath).Split(';').Contains($bin)) { Fail 'the bin directory is not on the user PATH' }
    # A new process takes the PATH from the registry: both shells must find sumi.
    $fresh = [Environment]::ExpandEnvironmentVariables([Environment]::GetEnvironmentVariable('Path', 'Machine')) + ';' + [Environment]::ExpandEnvironmentVariables((Get-RawUserPath))
    $saved = $env:Path
    $env:Path = $fresh
    try {
        if ((cmd /c 'sumi --version') -ne "sumi $version") { Fail 'cmd does not find sumi' }
        if ((& $powershell -NoProfile -Command 'sumi --version') -ne "sumi $version") { Fail 'PowerShell does not find sumi' }
    } finally { $env:Path = $saved }
    Ok "installed $version"

    Sumi doctor | Out-Null
    Ok 'doctor finds GIMP and Inkscape'

    Sumi --session t session.new --backend gimp --width 64 --height 48 | Out-Null
    'gimp.layer.new({name:"a", fill:"#c03020"}); return 1' | & $sumi --session t script - --root $t | Out-Null
    if ($LASTEXITCODE) { Fail 'the GIMP script failed' }
    Sumi --session t doc.export --path "$t\a.png" | Out-Null
    Sumi --session u session.new --backend inkscape --width 64 --height 48 | Out-Null
    'svg.el("rect",{width:9,height:9}); return 1' | & $sumi --session u script - --root $t | Out-Null
    if ($LASTEXITCODE) { Fail 'the Inkscape script failed' }
    Sumi --session u doc.export --path "$t\b.png" | Out-Null
    if ((Png-Size "$t\a.png") -ne '64x48' -or (Png-Size "$t\b.png") -ne '64x48') { Fail 'the exported files are not 64x48 pictures' }
    Sumi session.stop_all | Out-Null
    Ok 'a session in each program'

    if (-not (Install @()).Contains('already installed')) { Fail 'installed twice' }
    [IO.Directory]::Delete("$prefix\current", $false)
    $out = Install @('-Version', $version)
    if (-not $script:installed -or -not (Test-Path $sumi)) { Fail "the junction did not come back: $out" }
    # The form that passes no arguments, as piped to iex.
    $env:LOCALAPPDATA = $fakeLocal
    try { $out = & $powershell -NoProfile -ExecutionPolicy Bypass -Command "Get-Content -Raw '$repo\install.ps1' | Invoke-Expression" 2>&1 | ForEach-Object { "$_" } } finally { $env:LOCALAPPDATA = $realLocal }
    if ($LASTEXITCODE -or -not ($out -join "`n").Contains('already installed')) { Fail "piped to iex: $out" }
    Ok 'installed over itself'

    # An older version in place: updated, kept, and dropped by the update after that. One that is
    # running cannot be removed and stays.
    Move-Item "$prefix\versions\$version" "$prefix\versions\0.0.1"
    [IO.Directory]::Delete("$prefix\current", $false)
    New-Item -ItemType Junction -Path "$prefix\current" -Target "$prefix\versions\0.0.1" | Out-Null
    New-Item -ItemType Directory "$prefix\versions\0.0.0" | Out-Null
    New-Item -ItemType Directory "$prefix\versions\0.0.2\bin" | Out-Null
    Copy-Item "$env:SystemRoot\System32\ping.exe" "$prefix\versions\0.0.2\bin\ping.exe"
    $running = Start-Process "$prefix\versions\0.0.2\bin\ping.exe" -ArgumentList '-n', '120', '127.0.0.1' -PassThru -WindowStyle Hidden
    try {
        $out = Install @()
        if (-not $script:installed) { Fail "the update failed: $out" }
        if (-not $out.Contains('keep using 0.0.1')) { Fail 'no word about the previous version' }
        if ((Get-Item "$prefix\current").Target -notlike "*versions\$version") { Fail 'current was not moved' }
        if (-not (Test-Path "$prefix\versions\0.0.1")) { Fail 'the previous version is gone' }
        if (Test-Path "$prefix\versions\0.0.0") { Fail 'an old version stayed' }
        if (-not (Test-Path "$prefix\versions\0.0.2\bin\ping.exe")) { Fail 'a running version was removed' }
    } finally {
        Stop-Process -Id $running.Id -Force -ErrorAction SilentlyContinue
        $running.WaitForExit()
    }
    Ok 'updated, and a running version stays'

    Refused "is $version, not 9.9.9" @('-Version', '9.9.9')
    $env:SUMI_RELEASE_URL = ''
    Refused 'not a version' @('-Version', '../../x')
    $env:SUMI_RELEASE_URL = $release
    New-Item -ItemType Directory "$t\bad" | Out-Null
    Copy-Item "$release\$archive" "$t\bad\"
    [IO.File]::WriteAllText("$t\bad\SHA256SUMS", ('0' * 64) + "  $archive`n")
    $env:SUMI_RELEASE_URL = "$t\bad"
    Refused 'checksum mismatch' @()
    $env:SUMI_RELEASE_URL = "$t\nowhere"
    Refused 'no release at' @()
    $env:SUMI_RELEASE_URL = $release
    if ((Sumi --version) -ne "sumi $version") { Fail 'a refused install broke the one in place' }
    if (Get-ChildItem "$prefix\versions" -Force -Filter '.install*') { Fail 'temporary files stayed' }
    Ok 'refusals leave the install alone'

    New-Item -ItemType Directory "$t\own\data" | Out-Null
    Set-Content "$t\own\data\file" 'mine'
    $env:SUMI_PREFIX = "$t\own\data"
    Refused 'was not made by this script' @()
    Install @('uninstall') | Out-Null
    if ((Get-Content "$t\own\data\file") -ne 'mine') { Fail "touched files that are not sumi's" }
    Remove-Item Env:SUMI_PREFIX
    Ok "other people's files stay"

    $out = Install @('uninstall')
    if (-not $script:installed) { Fail "uninstall failed: $out" }
    if (Test-Path $prefix) { Fail "left behind: $prefix" }
    if ((Get-RawUserPath) -ne $pathBefore) { Fail "the user PATH is not what it was: '$pathBefore' became '$(Get-RawUserPath)'" }
    if (Test-Path $home_sumi) { Fail 'the test made ~\.sumi' }
    if ((Test-Path $real_home_sumi) -ne $had_real_home_sumi) { Fail 'the test changed your real ~\.sumi' }
    $profileAfter = Get-ProfileState
    if ((Compare-Object $profileBefore $profileAfter)) { Fail "the test changed your real profile:`n$((Compare-Object $profileBefore $profileAfter | ForEach-Object { $_.SideIndicator + ' ' + $_.InputObject }) -join "`n")" }
    # GIMP and Inkscape keep their own profiles and recent-files lists in the home; nothing of sumi's may stay there.
    $left = Get-ChildItem $userHome -Recurse -Force -Filter '*sumi*' -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName }
    if ($left) { Fail "left behind: $($left -join ', ')" }
    Ok 'uninstalled, nothing left'
} finally {
    if (Test-Path $sumi) { & $sumi session.stop_all *>$null }
    # The user PATH goes back to what it was even when a step failed.
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try {
        if ((Get-RawUserPath) -ne $pathBefore) { $key.SetValue('Path', $pathBefore, [Microsoft.Win32.RegistryValueKind]::ExpandString) }
    } finally { $key.Close() }
    Remove-Item -Recurse -Force $t -ErrorAction SilentlyContinue
}
