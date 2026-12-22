# Installs sumi for Windows x86_64 from its GitHub releases.
#
#   irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1 | iex
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1))) -Version 0.3.2
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1))) uninstall
#
# SUMI_INSTALL_VERSION  a version to install instead of the latest, as -Version
# SUMI_PREFIX           where sumi goes: default %LOCALAPPDATA%\sumi, holding versions\<version>\ (bin\,
#                       skills\), current, a junction to versions\<version>, and install.json, the receipt.
#                       <prefix>\current\bin is added to your user PATH.
# SUMI_RELEASE_URL      a directory, or the URL of one, holding a release's archive and SHA256SUMS,
#                       instead of GitHub: a mirror or a local build (scripts/build-release.ps1)
#
# The archive must match the release's SHA256SUMS. Both come from GitHub over HTTPS; releases are
# not signed.
#
# An update unpacks the new version beside the old one and moves current to it. The previous version
# stays until the next update, because a running session may still use it.
param(
    [ValidateSet('install', 'uninstall')][string]$Action = 'install',
    [string]$Version = ''
)

function Install-Sumi {
    param([string]$Action, [string]$Requested)
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch {}

    $repo = 'andresperezl/sumi'
    $platform = 'windows-x86_64'

    function Fail($message) { throw "sumi install: $message" }

    # Ours: a prefix this script made.
    function Test-Ours($dir) {
        $receipt = Join-Path $dir 'install.json'
        if ((Test-Path -LiteralPath $receipt) -and ((Get-Content -Raw -LiteralPath $receipt) -match '"app":"sumi"')) { return $true }
        $names = @(Get-ChildItem -LiteralPath $dir -Force | ForEach-Object { $_.Name })
        return ($names.Count -eq 1 -and $names[0] -eq 'versions') # stopped before its receipt
    }

    function Test-Version($v) {
        return ($v -match '^[0-9][0-9A-Za-z.-]*$') -and ($v -notmatch '\.\.') -and ($v -match '^[^.]+\.[^.]+\.[^.]+')
    }

    function Same-Dir($a, $b) { return $a.TrimEnd('\').Equals($b.TrimEnd('\'), [StringComparison]::OrdinalIgnoreCase) }

    # The user's PATH is edited where it is stored, keeping its type, so that %VARIABLES% in it keep working.
    function Edit-UserPath($dir, [bool]$add) {
        $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
        try {
            $raw = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
            try { $kind = $key.GetValueKind('Path') } catch {}
            $entries = @($raw -split ';')
            $has = @($entries | Where-Object { $_ -and (Same-Dir $_ $dir) }).Count -gt 0
            if ($add -and -not $has) {
                $key.SetValue('Path', $(if ($raw) { "$raw;$dir" } else { $dir }), $kind)
            } elseif (-not $add -and $has) {
                $key.SetValue('Path', (@($entries | Where-Object { -not ($_ -and (Same-Dir $_ $dir)) }) -join ';'), $kind)
            } else {
                return
            }
        } finally {
            $key.Close()
        }
        # Tells running programs, such as Explorer, to read the PATH again.
        try {
            if (-not ('SumiInstall.Native' -as [type])) {
                Add-Type -Namespace SumiInstall -Name Native -MemberDefinition '[System.Runtime.InteropServices.DllImport("user32.dll", SetLastError = true, CharSet = System.Runtime.InteropServices.CharSet.Auto)] public static extern System.IntPtr SendMessageTimeout(System.IntPtr hWnd, uint Msg, System.UIntPtr wParam, string lParam, uint flags, uint timeout, out System.UIntPtr result);'
            }
            $result = [UIntPtr]::Zero
            [void][SumiInstall.Native]::SendMessageTimeout([IntPtr]0xffff, 0x1A, [UIntPtr]::Zero, 'Environment', 2, 3000, [ref]$result)
        } catch {}
    }

    function Edit-SessionPath($dir, [bool]$add) {
        $rest = @($env:Path -split ';' | Where-Object { $_ -and -not (Same-Dir $_ $dir) })
        $env:Path = (@($(if ($add) { $dir })) + $rest | Where-Object { $_ }) -join ';'
    }

    # Removes a junction without touching what it points to.
    function Remove-Junction($path) {
        if (Test-Path -LiteralPath $path) { [IO.Directory]::Delete($path, $false) }
    }

    function Get-File($name) {
        $to = Join-Path $tmp $name
        if (Test-Path -LiteralPath $base -PathType Container) {
            Copy-Item -LiteralPath (Join-Path $base $name) $to
        } else {
            Invoke-WebRequest -UseBasicParsing -Uri "$base/$name" -OutFile $to
        }
    }

    $prefix = $env:SUMI_PREFIX
    if (-not $prefix) { $prefix = Join-Path $env:LOCALAPPDATA 'sumi' }
    if (-not [IO.Path]::IsPathRooted($prefix)) { $prefix = Join-Path (Get-Location).Path $prefix }
    $prefix = [IO.Path]::GetFullPath($prefix).TrimEnd('\')
    $bin = Join-Path $prefix 'current\bin'
    $wanted = if ($Requested) { $Requested } else { $env:SUMI_INSTALL_VERSION }
    if ($wanted) { $wanted = $wanted -replace '^v', '' }

    if ($Action -eq 'uninstall') {
        $removed = $false
        Edit-UserPath $bin $false
        Edit-SessionPath $bin $false
        if ((Test-Path -LiteralPath $prefix) -and (Test-Ours $prefix)) {
            try {
                Remove-Junction (Join-Path $prefix 'current')
                Remove-Item -LiteralPath $prefix -Recurse -Force
            } catch {
                Fail "could not remove $prefix ($($_.Exception.Message)). A session may still be using it: run 'sumi session.stop_all', then uninstall again."
            }
            Write-Host "Removed $prefix"
            $removed = $true
        }
        if (-not $removed) { Write-Host "There is no sumi installed by this script at $prefix." }
        Write-Host "Sessions stay in %USERPROFILE%\.sumi, and copies of the skill where you put them; remove them yourself if you no longer want them."
        return
    }

    if (-not [Environment]::Is64BitOperatingSystem -or $env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') {
        Fail 'there are builds for Windows x86_64 only'
    }
    # Refused before anything is downloaded or changed.
    if ((Test-Path -LiteralPath $prefix) -and @(Get-ChildItem -LiteralPath $prefix -Force).Count -gt 0 -and -not (Test-Ours $prefix)) {
        Fail "$prefix exists and was not made by this script; move it away, or set SUMI_PREFIX"
    }

    $latest = "https://github.com/$repo/releases/latest/download"
    if ($env:SUMI_RELEASE_URL) {
        $base = $env:SUMI_RELEASE_URL.TrimEnd('/', '\')
    } elseif ($wanted) {
        if (-not (Test-Version $wanted)) { Fail "'$wanted' is not a version like 0.1.0" }
        $base = "https://github.com/$repo/releases/download/v$wanted"
    } else {
        $base = $latest
    }

    New-Item -ItemType Directory -Force (Join-Path $prefix 'versions') | Out-Null
    $tmp = Join-Path $prefix ('versions\.install.' + [guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory $tmp | Out-Null
    $installed = $false
    try {
        try { Get-File 'SHA256SUMS' } catch { Fail "no release at $base" }
        $archive = $null
        foreach ($line in (Get-Content -LiteralPath (Join-Path $tmp 'SHA256SUMS'))) {
            $parts = $line -split '\s+', 2
            if ($parts.Count -eq 2 -and ($parts[1].TrimStart('*') -match "^sumi-(.+)-$platform\.zip$")) {
                $archive = $parts[1].TrimStart('*'); $expected = $parts[0].ToLower(); $version = $Matches[1]; break
            }
        }
        if (-not $archive -or -not (Test-Version $version)) { Fail "the release at $base has no $platform build" }
        if ($wanted -and $wanted -ne $version) { Fail "the release at $base is $version, not $wanted" }
        # By name from here on: "latest" may move between two downloads.
        if ($base -eq $latest) { $base = "https://github.com/$repo/releases/download/v$version" }

        $previous = $null
        $current = Join-Path $prefix 'current'
        if (Test-Path -LiteralPath $current) {
            $target = (Get-Item -LiteralPath $current -Force).Target
            if ($target) { $previous = Split-Path -Leaf ([string]@($target)[0]) }
        }
        $receipt = Join-Path $prefix 'install.json'
        if ($previous -eq $version -and (Test-Path -LiteralPath $receipt) -and
            ((Get-Content -Raw -LiteralPath $receipt) -match "`"sha256`":`"$expected`"") -and
            (Test-Path -LiteralPath (Join-Path $bin 'sumi.exe'))) {
            Write-Host "sumi $version is already installed."
        } else {
            Write-Host "Downloading sumi $version..."
            try { Get-File $archive } catch { Fail "could not download $base/$archive" }
            $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $tmp $archive)).Hash.ToLower()
            if ($expected -ne $actual) { Fail "checksum mismatch for $archive (expected $expected, got $actual)" }
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $tmp $archive), (Join-Path $tmp 'unpacked'))
            $new = Join-Path $tmp "unpacked\sumi-$version-$platform"
            if (-not (Test-Path -LiteralPath (Join-Path $new 'skills\sumi\SKILL.md'))) { Fail "$archive is not a sumi release" }
            & (Join-Path $new 'bin\sumi.exe') --version | Out-Null
            if ($LASTEXITCODE) { Fail 'the downloaded sumi does not run on this system' }

            $json = [ordered]@{ app = 'sumi'; version = $version; sha256 = $expected; root = $prefix } | ConvertTo-Json -Compress
            [IO.File]::WriteAllText((Join-Path $tmp 'install.json'), $json + "`n", (New-Object Text.UTF8Encoding $false))
            $dest = Join-Path $prefix "versions\$version"
            if (Test-Path -LiteralPath $dest) {
                try { Move-Item -LiteralPath $dest (Join-Path $tmp 'replaced') } catch { Fail "sumi $version is running; run 'sumi session.stop_all' and install again" }
            }
            Move-Item -LiteralPath $new $dest
            $installed = $true
            New-Item -ItemType Junction -Path (Join-Path $tmp 'current') -Target $dest | Out-Null
            if (Test-Path -LiteralPath $current) { [IO.Directory]::Move($current, (Join-Path $tmp 'previous-current')) }
            [IO.Directory]::Move((Join-Path $tmp 'current'), $current)
            Remove-Junction (Join-Path $tmp 'previous-current')
            Move-Item -Force -LiteralPath (Join-Path $tmp 'install.json') $receipt

            # A version still running cannot be removed; it goes with a later update.
            foreach ($old in (Get-ChildItem -LiteralPath (Join-Path $prefix 'versions') -Directory | Where-Object { $_.Name -notlike '.install.*' })) {
                if ($old.Name -ne $version -and $old.Name -ne $previous) {
                    Remove-Item -LiteralPath $old.FullName -Recurse -Force -ErrorAction SilentlyContinue
                }
            }
        }

        Edit-UserPath $bin $true
        Edit-SessionPath $bin $true
        $exe = Join-Path $bin 'sumi.exe'
        Write-Host "Installed $(& $exe --version): $exe"
        Write-Host "Skill for your agent: $(Join-Path $prefix 'current\skills\sumi')"
        if ($previous -and $previous -ne $version) { Write-Host "Sessions already open keep using $previous until they are closed." }
        Write-Host "$bin is on your PATH; programs that are already open need to be started again to see it."

        # In a runtime of its own, so that checking leaves nothing in %USERPROFILE%\.sumi.
        $before = $env:SUMI_RUNTIME_DIR
        $env:SUMI_RUNTIME_DIR = Join-Path $tmp 'runtime'
        $ErrorActionPreference = 'Continue'
        try {
            $text = (& $exe doctor --pretty 2>$null) -join "`n"
            $ok = ($LASTEXITCODE -eq 0)
        } finally {
            $ErrorActionPreference = 'Stop'
            if ($null -eq $before) { Remove-Item Env:SUMI_RUNTIME_DIR -ErrorAction SilentlyContinue } else { $env:SUMI_RUNTIME_DIR = $before }
        }
        if ($ok) {
            Write-Host 'GIMP 3.2 and Inkscape 1.4 were found. Ready.'
        } else {
            Write-Host ''
            Write-Host 'sumi is installed, but something it needs is missing (sumi doctor):'
            try {
                foreach ($c in ($text | ConvertFrom-Json).checks) {
                    if ($c.ok -ne $true -and $c.optional -ne $true) { Write-Host "  $($c.name): $($c.detail)" }
                }
            } catch {}
            Write-Host 'sumi does not install GIMP or Inkscape. Get GIMP 3.2 and Inkscape 1.4 (gimp.org, inkscape.org), or point'
            Write-Host 'SUMI_GIMP_BINARY (gimp-console) and SUMI_INKSCAPE_BINARY at them. Then run: sumi doctor'
        }
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
        if (-not $installed) {
            foreach ($dir in (Join-Path $prefix 'versions'), $prefix) {
                if ((Test-Path -LiteralPath $dir) -and @(Get-ChildItem -LiteralPath $dir -Force).Count -eq 0) { Remove-Item -LiteralPath $dir -ErrorAction SilentlyContinue }
            }
        }
    }
}

# Last, so that a download cut short runs nothing.
try {
    Install-Sumi -Action $Action -Requested $Version
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    # Run as a file it ends with a failure code; piped to iex it must not close your session.
    if ($PSCommandPath) { exit 1 }
    $global:LASTEXITCODE = 1
}
