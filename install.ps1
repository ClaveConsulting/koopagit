<#
.SYNOPSIS
KoopaGit setup wizard for Windows (macOS and Linux: install.sh).

.DESCRIPTION
Checks every prerequisite, installs the missing ones, installs KoopaGit,
optionally registers the experimental Explorer extension, and verifies the
result. Choose the recommended setup to accept every default with one key
press, or customize the install location and each option. Run it again to
update.

KoopaGit is installed in one of two ways:

- Prebuilt. Outside a checkout it downloads the latest release for this
  machine ($env:KOOPAGIT_VERSION: that release instead), checks its SHA-256
  checksum against SHA256SUMS and runs the installer inside it, so it also
  works as
    irm https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1 | iex
  The installer inside an extracted release archive installs the programs
  next to it. A prebuilt install needs only Git for Windows.
- From source. In a checkout, with -FromSource, or when no release fits this
  machine (Windows on ARM64, or no release published yet), it installs the
  Visual Studio C++ Build Tools and Rust when they are missing, and builds
  KoopaGit. Outside a checkout it clones the sources into $env:KOOPAGIT_SRC
  (default: %LOCALAPPDATA%\KoopaGit\src).

Both ways write an Add/Remove Programs entry and a KoopaGit Start Menu folder
(Settings, About KoopaGit), and copy this installer into the install folder,
which the entry runs to uninstall.

Everything runs as you; only installing into Program Files asks for
administrator rights (one UAC prompt). The Explorer extension, the
Add/Remove Programs entry and the Start Menu folder are for every user from
Program Files, and only for you (no admin rights) from the "only for you"
location.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File .\install.ps1
.EXAMPLE
.\install.ps1 -Check
.EXAMPLE
.\install.ps1 -Uninstall
.EXAMPLE
.\install.ps1 -Update
Update the existing installation with its current settings, without asking
(what `koopagit update` runs).
.EXAMPLE
.\install.ps1 -FromSource
Build KoopaGit from source instead of downloading it.
#>
[CmdletBinding()]
param(
    # Only report what is installed and what is missing.
    [switch]$Check,
    # Remove KoopaGit.
    [switch]$Uninstall,
    # Use the recommended setup without asking.
    [switch]$Yes,
    # Update the existing installation with its current settings, without asking.
    [switch]$Update,
    # Register the (experimental) Explorer extension without asking.
    [switch]$Explorer,
    # Build KoopaGit from source instead of downloading it.
    [switch]$FromSource,
    # Wait for Enter before the window closes.
    [switch]$PauseAtEnd,
    # Install location.
    [string]$Dest = "$env:ProgramFiles\KoopaGit",
    # Internal: the step run in the elevated process (install | uninstall).
    [string]$ElevatedStep = '',
    # Internal: who the elevated step registers the Explorer extension for (machine | user).
    [string]$RegisterScope = 'machine',
    # Internal: the folder the elevated install step takes the programs from
    # (a checkout or an extracted archive).
    [string]$Source = '',
    [string]$Log = ''
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$MinRust = [version]'1.92'
$ProjectUrl = 'https://github.com/ClaveConsulting/koopagit'
$RepoUrl = "$ProjectUrl.git"
$ReleasesUrl = "$ProjectUrl/releases"
# The release archive for Windows x64 (see scripts/package-release.sh).
$ArchivePlatform = 'windows-x64'
$UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\KoopaGit'
# The Start Menu shortcuts: file, koopagit-proc.exe arguments, description.
$Shortcuts = @(
    @('Settings.lnk', '/command:settings', 'KoopaGit settings'),
    @('About KoopaGit.lnk', '/command:about', 'About KoopaGit')
)
$MenuClsid = '{5e1a8f00-6b4c-4d1f-9a2e-7c0d3b1e4a00}'
$Binaries = 'koopagit-proc.exe', 'koopagit-merge.exe', 'koopagit-askpass.exe', 'koopagit_explorer.dll'
# Overlay icon names. Mirrors Overlay::icon_name in crates/koopagit-shell/src/overlay.rs.
$OverlayIcons = 'Conflict', 'Modified', 'Deleted', 'ReadOnly', 'Locked', 'Added', 'Normal', 'Ignored', 'Unversioned'
$Crates = 'koopagit-proc', 'koopagit-merge', 'koopagit-askpass', 'koopagit-explorer'
$ProgramFilesDest = "$env:ProgramFiles\KoopaGit"
$UserDest = "$env:LOCALAPPDATA\Programs\KoopaGit"
$DestGiven = $PSBoundParameters.ContainsKey('Dest')
# This run's arguments, passed on to the installer inside a downloaded archive.
$PSBoundParametersAtStart = @{}
foreach ($k in $PSBoundParameters.Keys) { $PSBoundParametersAtStart[$k] = $PSBoundParameters[$k] }
# -Update never asks: it acts as -Yes everywhere.
if ($Update) { $Yes = [switch]$true }

# ---------------------------------------------------------------- terminal

# The file stays ASCII (Windows PowerShell 5.1 misreads UTF-8 without a BOM),
# so the glyphs are built from code points.
$G = @{
    Ok = [string][char]0x221A; Fail = 'x'; Warn = '!'
    Now = [string][char]0x25CF; Todo = [string][char]0x25CB
    Line = [string][char]0x2501; Full = [string][char]0x2588; Empty = [string][char]0x2591
}
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { Write-Verbose 'The console keeps its encoding.' }

# The full-screen wizard (screens, spinners, arrow-key menus) needs a real
# console; otherwise everything is printed line by line.
$Fancy = (-not $Check) -and (-not $ElevatedStep) -and ($Host.Name -eq 'ConsoleHost') -and
    -not [Console]::IsOutputRedirected -and -not [Console]::IsInputRedirected
$Steps = @('Check', 'Setup', 'Prepare', 'Build', 'Install', 'Finish')
$LogDir = Join-Path $env:LOCALAPPDATA 'KoopaGit'
$LogFile = Join-Path $LogDir 'install.log'

function Get-Width { try { [Math]::Max(40, [Console]::WindowWidth) } catch { 80 } }

# Write one status line in place, padded so it overwrites what was there.
function Write-InPlace([string]$text, [string]$color = 'Gray') {
    $w = (Get-Width) - 1
    if ($text.Length -gt $w) { $text = $text.Substring(0, $w) }
    Write-Host ("`r" + $text.PadRight($w)) -NoNewline -ForegroundColor $color
}

function Format-Time([TimeSpan]$t) {
    if ($t.TotalSeconds -ge 60) { '{0}m {1:00}s' -f [int][Math]::Floor($t.TotalMinutes), $t.Seconds }
    else { '{0}s' -f [int]$t.TotalSeconds }
}

function Show-Screen([int]$n, [string]$title) {
    $count = $script:Steps.Count
    if (-not $Fancy) { Write-Host ''; Write-Host "==> [$n/$count] $title" -ForegroundColor Cyan; return }
    Clear-Host
    Write-Host ''
    Write-Host '  KoopaGit Setup' -NoNewline -ForegroundColor White
    Write-Host "  $script:PlatformLabel" -ForegroundColor DarkGray
    Write-Host ''
    $w = [Math]::Min((Get-Width) - 6, 64)
    $filled = [int][Math]::Floor($w * $n / $count)
    Write-Host '  ' -NoNewline
    Write-Host ($G.Line * $filled) -NoNewline -ForegroundColor Cyan
    Write-Host ($G.Line * ($w - $filled)) -ForegroundColor DarkGray
    Write-Host '  ' -NoNewline
    for ($i = 1; $i -le $count; $i++) {
        $name = $script:Steps[$i - 1]
        if ($i -lt $n) { Write-Host "$($G.Ok) $name   " -NoNewline -ForegroundColor Green }
        elseif ($i -eq $n) { Write-Host "$($G.Now) $name   " -NoNewline -ForegroundColor Cyan }
        else { Write-Host "$($G.Todo) $name   " -NoNewline -ForegroundColor DarkGray }
    }
    Write-Host ''
    Write-Host ''
    Write-Host "  Step $n of $count - $title" -ForegroundColor White
    Write-Host ''
}

# ---------------------------------------------------------------- output

function Ok($m) { Write-Host "  $($G.Ok) $m" -ForegroundColor Green }
function Warn($m) { Write-Host "  $($G.Warn) $m" -ForegroundColor Yellow }
function Bad($m) { Write-Host "  $($G.Fail) $m" -ForegroundColor Red }
function Info($m) { Write-Host "    $m" }
function Note($m) { Write-Host "    $m" -ForegroundColor DarkGray }
function Title($m) { Write-Host ''; Write-Host "  $m" -ForegroundColor White }
# Throw rather than exit: under `irm | iex`, exit would close the user's window.
function Fail($m) { throw $m }

# In the recommended setup every yes/no question takes its default.
$script:Auto = $false

function Confirm-Choice([string]$Question, [bool]$Default = $true) {
    if ($Yes -or $script:Auto) { return $Default }
    $hint = if ($Default) { '[Y/n]' } else { '[y/N]' }
    while ($true) {
        $r = Read-Host "  ? $Question $hint"
        if ($r -eq '') { return $Default }
        if ($r -match '^[yY]') { return $true }
        if ($r -match '^[nN]') { return $false }
    }
}

function Ask([string]$Question, [string]$Default) {
    if ($Yes) { return $Default }
    $r = Read-Host "  ? $Question [$Default]"
    if ($r) { return $r } else { return $Default }
}

# Arrow keys (or the item's number) move, Enter picks. Items are
# "Label|Description"; returns the chosen item's number.
function Select-Menu([int]$Default, [string[]]$Items) {
    if ($Yes) { return $Default }
    $labels = $Items | ForEach-Object { ($_ -split '\|', 2)[0] }
    $pad = ($labels | Measure-Object -Property Length -Maximum).Maximum
    if (-not $Fancy) {
        for ($i = 0; $i -lt $Items.Count; $i++) {
            $p = $Items[$i] -split '\|', 2
            Write-Host ("    {0}) {1}  {2}" -f ($i + 1), $p[0].PadRight($pad), $p[1])
        }
        while ($true) {
            $r = Read-Host "  ? Choice [$Default]"
            if ($r -eq '') { return $Default }
            if ($r -match '^\d+$' -and [int]$r -ge 1 -and [int]$r -le $Items.Count) { return [int]$r }
        }
    }
    $sel = $Default
    $width = (Get-Width) - 1
    $draw = {
        for ($i = 0; $i -lt $Items.Count; $i++) {
            $p = $Items[$i] -split '\|', 2
            $desc = if ($p.Count -gt 1) { $p[1] } else { '' }
            if ($i + 1 -eq $sel) {
                Write-Host '  > ' -NoNewline -ForegroundColor Cyan
                Write-Host $p[0].PadRight($pad) -NoNewline -ForegroundColor White
                Write-Host ('  ' + $desc).PadRight([Math]::Max(0, $width - 4 - $pad))
            } else {
                Write-Host ('    ' + $p[0].PadRight($pad)) -NoNewline
                Write-Host ('  ' + $desc).PadRight([Math]::Max(0, $width - 4 - $pad)) -ForegroundColor DarkGray
            }
        }
    }
    [Console]::CursorVisible = $false
    try {
        & $draw
        # Measured after drawing, in case drawing scrolled the window.
        $top = [Console]::CursorTop - $Items.Count
        while ($true) {
            $k = [Console]::ReadKey($true)
            if ($k.Key -eq 'Enter') { return $sel }
            if ($k.Key -eq 'UpArrow' -or $k.KeyChar -eq 'k') { $sel = if ($sel -le 1) { $Items.Count } else { $sel - 1 } }
            elseif ($k.Key -eq 'DownArrow' -or $k.KeyChar -eq 'j') { $sel = if ($sel -ge $Items.Count) { 1 } else { $sel + 1 } }
            elseif ("$($k.KeyChar)" -match '^[1-9]$' -and [int]"$($k.KeyChar)" -le $Items.Count) { $sel = [int]"$($k.KeyChar)" }
            [Console]::SetCursorPosition(0, $top)
            & $draw
        }
    } finally { [Console]::CursorVisible = $true }
}

# ---------------------------------------------------------------- tasks

# Quote arguments for Start-Process, which takes a single command line.
function Join-Arguments([string[]]$Arguments) {
    ($Arguments | ForEach-Object {
            # Backslashes before a quote, and before the closing quote, are doubled.
            if ($_ -match '[\s"]') { '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"' } else { $_ }
        }) -join ' '
}

# Run regsvr32 and wait for it. It is a GUI program, so Invoke-Native would
# not wait; /s keeps it from showing a message box.
function Invoke-Regsvr32([string[]]$Arguments) {
    Write-Host "    > regsvr32 $($Arguments -join ' ')" -ForegroundColor DarkGray
    $p = Start-Process regsvr32.exe -ArgumentList (Join-Arguments $Arguments) -Wait -PassThru -WindowStyle Hidden
    if ($p.ExitCode -ne 0) { Fail "regsvr32 failed (exit code $($p.ExitCode))" }
}

# Run a native command, show it, and fail on a non-zero exit code.
function Invoke-Native([string]$Exe, [string[]]$Arguments) {
    Write-Host "    > $Exe $($Arguments -join ' ')" -ForegroundColor DarkGray
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { Fail "$Exe exited with code $LASTEXITCODE" }
}

# Read a file another process is still writing.
function Read-Shared([string]$path) {
    if (-not (Test-Path $path)) { return '' }
    $fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite, Delete')
    try { (New-Object IO.StreamReader($fs)).ReadToEnd() } finally { $fs.Dispose() }
}

function Show-LogTail {
    Write-Host ''
    Write-Host '  End of the log:' -ForegroundColor DarkGray
    Get-Content $LogFile -Tail 25 | ForEach-Object { Write-Host "    $_" }
}

# Run a native command behind a spinner (or, with -Build, a progress bar fed by
# cargo's "Compiling" lines), its output going to the log. For the bar, the
# dependencies ($Totals[0] crates) fill the first 60%; KoopaGit's own crates
# ($Totals[1]), which take most of the time, share the last 40%.
function Invoke-Task([string]$Label, [string]$Exe, [string[]]$Arguments, [int[]]$Totals = @(0, 0), [switch]$Build) {
    Add-Content $LogFile "`r`n> $Exe $($Arguments -join ' ')"
    if (-not $Fancy) {
        Info "$Label..."
        Invoke-Native $Exe $Arguments
        Ok $Label
        return
    }
    $path = (Get-Command $Exe -CommandType Application | Select-Object -First 1).Source
    $out = "$LogFile.out"
    $err = "$LogFile.err"
    $p = Start-Process -FilePath $path -ArgumentList (Join-Arguments $Arguments) -NoNewWindow -PassThru `
        -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle # keeps ExitCode available after exit
    if ($Build) { Write-Host "  $Label" }
    $code = Wait-Task $Label $p $err $Totals ([bool]$Build)
    foreach ($f in $out, $err) {
        if (Test-Path $f) { Add-Content $LogFile (Get-Content $f -Raw); Remove-Item $f }
    }
    if ($code -ne 0) { Show-LogTail; Fail "$Label failed (exit code $code)" }
}

function Wait-Task([string]$Label, $Proc, [string]$ErrFile, [int[]]$Totals, [bool]$Build) {
    $frames = '|', '/', '-', '\'
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $n = 0
    $barW = [Math]::Max(10, [Math]::Min((Get-Width) - 6, 64) - 32)
    $pct = 0
    $crate = ''
    [Console]::CursorVisible = $false
    try {
        while (-not $Proc.HasExited) {
            if ($Build) {
                if ($n % 4 -eq 0) {
                    $lines = @((Read-Shared $ErrFile) -split "`n" | Where-Object { $_ -match '^\s*Compiling ' })
                    $ws = @($lines | Where-Object { $_.Contains("($script:Src\") }).Count
                    $deps = $lines.Count - $ws
                    $crate = if ($lines.Count) { ($lines[-1].Trim() -split '\s+')[1] } else { '' }
                    $pct = if ($Totals[0] -gt 0) { [Math]::Min(60, [int][Math]::Floor($deps * 60 / $Totals[0])) } else { 0 }
                    if ($Totals[1] -gt 0) { $pct += [int][Math]::Floor($ws * 40 / $Totals[1]) }
                    $pct = [Math]::Min(99, $pct)
                }
                $filled = [int]($barW * $pct / 100)
                Write-InPlace ('  ' + $frames[$n % 4] + ' ' + ($G.Full * $filled) + ($G.Empty * ($barW - $filled)) +
                    (' {0,3}%  {1,-18} {2}' -f $pct, $crate, (Format-Time $sw.Elapsed))) Cyan
                Start-Sleep -Milliseconds 125
            } else {
                Write-InPlace ("  {0} {1}  {2}" -f $frames[$n % 4], $Label, (Format-Time $sw.Elapsed)) Cyan
                Start-Sleep -Milliseconds 120
            }
            $n++
        }
        $Proc.WaitForExit()
    } finally { [Console]::CursorVisible = $true }
    if ($Build) { Write-InPlace ('    ' + ($G.Full * $barW) + ' 100%') Cyan; Write-Host '' }
    if ($Proc.ExitCode -eq 0) {
        Write-InPlace ("  {0} {1}  {2}" -f $G.Ok, $Label, (Format-Time $sw.Elapsed)) Green
    } else {
        Write-InPlace ("  {0} {1}" -f $G.Fail, $Label) Red
    }
    Write-Host ''
    return $Proc.ExitCode
}

# ---------------------------------------------------------------- helpers

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    ([Security.Principal.WindowsPrincipal]$id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Test-Command($name) { [bool](Get-Command $name -ErrorAction SilentlyContinue) }

$CargoBin = if ($env:CARGO_HOME) { "$env:CARGO_HOME\bin" } else { "$env:USERPROFILE\.cargo\bin" }

# Pick up programs installed by winget or rustup during this session.
function Update-SessionPath {
    $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' +
        [Environment]::GetEnvironmentVariable('Path', 'User')
    if ((Test-Path $CargoBin) -and ($env:Path -notlike "*$CargoBin*")) { $env:Path = "$CargoBin;$env:Path" }
}

function Test-Checkout($dir) {
    $dir -and (Test-Path (Join-Path $dir 'Cargo.toml')) -and (Test-Path (Join-Path $dir 'crates\koopagit-proc'))
}

# Whether $dir is an extracted release archive: VERSION and the programs.
function Test-Archive($dir) {
    [bool]($dir -and (Test-Path -LiteralPath (Join-Path $dir 'VERSION') -PathType Leaf) -and
        (Test-Path -LiteralPath (Join-Path $dir 'koopagit-proc.exe') -PathType Leaf))
}

# Where the programs and the overlay icons are in $root: a checkout's build
# output and the extension crate's icons, or an archive's own folders.
function Get-ProgramFolders($root) {
    if (Test-Checkout $root) {
        @{ Bin = Join-Path $root 'target\release'; Icons = Join-Path $root 'crates\koopagit-explorer\icons' }
    } else {
        @{ Bin = $root; Icons = Join-Path $root 'icons' }
    }
}

# The version in the Location header of releases/latest; nothing when the
# header is not a release tag (GitHub sends /releases when there is none).
function Get-ReleaseFromLocation([string]$location) {
    if ($location -match '/releases/tag/v([^/\s]+)$') { return $Matches[1] }
    return $null
}

# The SHA-256 (lower case) of $file in the lines of a SHA256SUMS file.
function Get-ChecksumFor([string[]]$lines, [string]$file) {
    foreach ($l in $lines) {
        if ($l -match '^([0-9A-Fa-f]+) [ *](.+)$' -and $Matches[2] -ceq $file) { return $Matches[1].ToLowerInvariant() }
    }
    return $null
}

# The command line arguments of this run, for the installer inside a
# downloaded archive: set switches and string values, sorted by name.
# Not -PauseAtEnd: the run that downloads waits once at its own end, after
# the archive's installer has exited (also when that fails).
function Get-ForwardedArguments([hashtable]$bound) {
    $out = @()
    foreach ($k in ($bound.Keys | Sort-Object)) {
        if ($k -eq 'PauseAtEnd') { continue }
        $v = $bound[$k]
        if ($v -is [switch] -or $v -is [bool]) { if ($v) { $out += "-$k" } }
        else { $out += "-$k"; $out += [string]$v }
    }
    return $out
}

# The Add/Remove Programs entry's uninstall command: Windows PowerShell runs
# the installer copied into $dest.
function Get-UninstallCommand([string]$dest, [switch]$Quiet) {
    $ps = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe"
    $last = if ($Quiet) { '-Yes' } else { '-PauseAtEnd' }
    "`"$ps`" -NoProfile -ExecutionPolicy Bypass -File `"$dest\install.ps1`" -Uninstall -Dest `"$dest`" $last"
}

# Whether this process can write into $dir. A folder created for the test is
# removed again.
function Test-Writable($dir) {
    $created = -not (Test-Path $dir)
    try {
        New-Item -ItemType Directory -Force $dir -ErrorAction Stop | Out-Null
        $probe = Join-Path $dir '.koopagit-write-test'
        Set-Content $probe '' -ErrorAction Stop
        Remove-Item $probe
        return $true
    } catch { return $false }
    finally { if ($created) { Remove-Item $dir -Force -ErrorAction SilentlyContinue } }
}

# Who the Explorer extension is registered for: 'user' (HKCU, no admin rights)
# when $dest is the person's own folder or writable without admin rights,
# 'machine' (HKLM) otherwise.
function Get-RegisterScope([string]$dest) {
    $full = [IO.Path]::GetFullPath($dest)
    foreach ($own in $env:LOCALAPPDATA, $env:USERPROFILE) {
        if ($own -and $full.StartsWith($own.TrimEnd('\') + '\', 'OrdinalIgnoreCase')) { return 'user' }
    }
    if (-not (Test-Admin) -and (Test-Writable $dest)) { return 'user' }
    return 'machine'
}

function Test-UserRegistered { Test-Path "Registry::HKEY_CURRENT_USER\Software\Classes\CLSID\$MenuClsid" }
function Test-MachineRegistered { Test-Path "Registry::HKEY_LOCAL_MACHINE\Software\Classes\CLSID\$MenuClsid" }

function Restart-Explorer {
    Stop-Process -Name explorer -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 2
    # Windows normally restarts the shell itself.
    if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }
}

function Test-ExplorerRegistered {
    Test-Path "Registry::HKEY_CLASSES_ROOT\CLSID\$MenuClsid\InprocServer32"
}

# $p as a full path without a trailing separator (a drive root keeps its own).
function Resolve-InstallFolder([string]$p) {
    $full = [IO.Path]::GetFullPath($p)
    $trimmed = $full.TrimEnd('\', '/')
    if ($trimmed -and -not $trimmed.EndsWith(':')) { return $trimmed }
    return $full
}

function Test-SameFolder([string]$a, [string]$b) {
    if (-not $a -or -not $b) { return $false }
    $a.TrimEnd('\', '/') -ieq $b.TrimEnd('\', '/')
}

# The install folder in $scope's Add/Remove Programs entry, or $null.
function Get-RegisteredDest([string]$scope) {
    $key = Get-UninstallKeyPath $scope
    if (-not (Test-Path $key)) { return $null }
    $loc = (Get-ItemProperty -Path $key -ErrorAction SilentlyContinue).InstallLocation
    if ($loc) { return [string]$loc } else { return $null }
}

# The folder of an existing installation: the one the Add/Remove Programs
# entry names (yours first), else one of the two standard folders.
function Get-InstalledDest {
    foreach ($s in 'user', 'machine') {
        $d = Get-RegisteredDest $s
        if ($d -and (Test-Path (Join-Path $d 'koopagit-proc.exe'))) { return $d }
    }
    foreach ($d in $ProgramFilesDest, $UserDest) {
        if (Test-Path (Join-Path $d 'koopagit-proc.exe')) { return $d }
    }
    return $null
}

# Shorten the user's own folders for display.
function Format-Path([string]$p) {
    if ($p.StartsWith($env:LOCALAPPDATA, 'OrdinalIgnoreCase')) { return '%LOCALAPPDATA%' + $p.Substring($env:LOCALAPPDATA.Length) }
    if ($p.StartsWith($env:USERPROFILE, 'OrdinalIgnoreCase')) { return '~' + $p.Substring($env:USERPROFILE.Length) }
    return $p
}

$Arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
$VcComponent = if ($Arch -eq 'ARM64') { 'Microsoft.VisualStudio.Component.VC.Tools.ARM64' }
               else { 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64' }

function Get-VcTools {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { return $null }
    $p = & $vswhere -latest -products * -requires $VcComponent -property installationPath
    if ($p) { return $p } else { return $null }
}

function Get-RustVersion {
    if (-not (Test-Command rustc) -or -not (Test-Command cargo)) { return $null }
    if ((rustc --version) -match 'rustc (\d+\.\d+\.\d+)') { return [version]$Matches[1] }
    return $null
}

function Get-RustHost {
    $line = rustc -vV | Where-Object { $_ -like 'host:*' }
    return ($line -replace '^host:\s*', '')
}

# ---------------------------------------------------------------- elevated steps
# These run inside the elevated process (or inline when already elevated).

# Replace files in place. A DLL that Explorer has loaded can't be deleted, but
# it can be renamed out of the way.
function Copy-Replacing($from, $to) {
    if (Test-Path $to) {
        try { Remove-Item $to -Force }
        catch { Rename-Item $to ("{0}.old-{1}" -f (Split-Path $to -Leaf), [DateTime]::Now.Ticks) }
    }
    Copy-Item $from $to
}

# The KoopaGit files that exist in $dest. The only place that knows their names.
function Get-KoopaGitFiles($dest) {
    if (-not (Test-Path -LiteralPath $dest)) { return }
    foreach ($f in $Binaries) {
        $p = Join-Path $dest $f
        if (Test-Path -LiteralPath $p -PathType Leaf) { $p }
        Get-ChildItem -LiteralPath $dest -Filter "$f.old-*" -File | ForEach-Object { $_.FullName }
    }
    foreach ($f in 'koopagit.cmd', 'install.ps1') {
        $p = Join-Path $dest $f
        if (Test-Path -LiteralPath $p -PathType Leaf) { $p }
    }
    foreach ($n in $OverlayIcons) {
        $p = Join-Path $dest "icons\${n}Icon.ico"
        if (Test-Path -LiteralPath $p -PathType Leaf) { $p }
    }
}

function Get-UninstallKeyPath([string]$scope) {
    $hive = if ($scope -eq 'user') { 'HKEY_CURRENT_USER' } else { 'HKEY_LOCAL_MACHINE' }
    "Registry::$hive\$UninstallKey"
}

# The Start Menu folder of KoopaGit's shortcuts for $scope.
function Get-StartMenuFolder([string]$scope) {
    $programs = if ($scope -eq 'user') { 'Programs' } else { 'CommonPrograms' }
    Join-Path ([Environment]::GetFolderPath($programs)) 'KoopaGit'
}

# The Add/Remove Programs entry and the Start Menu shortcuts, for $scope.
function Register-Installation([string]$dest, [string]$scope) {
    $proc = Join-Path $dest 'koopagit-proc.exe'
    $version = ("$(& $proc --version)".Trim() -split '\s+')[-1]
    if ($LASTEXITCODE -ne 0 -or -not $version) { Fail "$proc --version failed" }
    $bytes = 0
    foreach ($p in @(Get-KoopaGitFiles $dest)) { $bytes += (Get-Item -LiteralPath $p).Length }
    $key = Get-UninstallKeyPath $scope
    New-Item -Path $key -Force | Out-Null
    $strings = [ordered]@{
        DisplayName = 'KoopaGit'; DisplayVersion = $version; Publisher = 'KoopaGit'
        DisplayIcon = "$proc,0"; InstallLocation = $dest
        UninstallString = Get-UninstallCommand $dest
        QuietUninstallString = Get-UninstallCommand $dest -Quiet
        URLInfoAbout = $ProjectUrl
    }
    foreach ($n in $strings.Keys) { New-ItemProperty -Path $key -Name $n -Value $strings[$n] -PropertyType String -Force | Out-Null }
    $dwords = [ordered]@{ NoModify = 1; NoRepair = 1; EstimatedSize = [int][Math]::Ceiling($bytes / 1KB) }
    foreach ($n in $dwords.Keys) { New-ItemProperty -Path $key -Name $n -Value $dwords[$n] -PropertyType DWord -Force | Out-Null }
    Ok $(if ($scope -eq 'user') { 'Added KoopaGit to Apps (Add/Remove Programs) for you' } else { 'Added KoopaGit to Apps (Add/Remove Programs) for every user' })

    $menu = Get-StartMenuFolder $scope
    New-Item -ItemType Directory -Force $menu | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    try {
        foreach ($s in $Shortcuts) {
            $lnk = $shell.CreateShortcut((Join-Path $menu $s[0]))
            $lnk.TargetPath = $proc
            $lnk.Arguments = $s[1]
            $lnk.Description = $s[2]
            $lnk.WorkingDirectory = $dest
            $lnk.IconLocation = "$proc,0"
            $lnk.Save()
        }
    } finally { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell) }
    Ok "Added the Start Menu shortcuts in $menu"
}

# Remove $scope's Add/Remove Programs entry and Start Menu shortcuts when
# they belong to the installation in $dest: the entry whose InstallLocation
# is $dest, and the shortcuts by name whose target is in $dest; then the
# Start Menu folder only when it is empty.
function Unregister-Installation([string]$scope, [string]$dest) {
    $key = Get-UninstallKeyPath $scope
    if ((Test-Path $key) -and (Test-SameFolder (Get-RegisteredDest $scope) $dest)) {
        Remove-Item -Path $key -Force
        Ok $(if ($scope -eq 'user') { 'Removed KoopaGit from Apps (Add/Remove Programs) for you' } else { 'Removed KoopaGit from Apps (Add/Remove Programs) for every user' })
    }
    $menu = Get-StartMenuFolder $scope
    if (-not (Test-Path -LiteralPath $menu)) { return }
    $shell = New-Object -ComObject WScript.Shell
    try {
        foreach ($s in $Shortcuts) {
            $p = Join-Path $menu $s[0]
            if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { continue }
            $target = $shell.CreateShortcut($p).TargetPath
            if (Test-SameFolder (Split-Path $target) $dest) { Remove-Item -LiteralPath $p -Force }
        }
    } finally { [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell) }
    if (-not (Get-ChildItem -LiteralPath $menu -Force)) {
        Remove-Item -LiteralPath $menu
        Ok "Removed the Start Menu folder $menu"
    } else { Info "Kept the Start Menu folder $menu`: it holds other files." }
}

# Copy the programs from $from (a checkout or an extracted archive) and the
# installer $installer into $dest, write the `koopagit` command, the
# Add/Remove Programs entry and the Start Menu shortcuts, and register the
# Explorer extension when asked.
function Install-Files($from, $installer, $dest, [bool]$register, [string]$scope) {
    $folders = Get-ProgramFolders $from
    New-Item -ItemType Directory -Force $dest | Out-Null
    foreach ($f in $Binaries) { Copy-Replacing (Join-Path $folders.Bin $f) (Join-Path $dest $f) }
    foreach ($f in $Binaries) {
        Get-ChildItem -LiteralPath $dest -Filter "$f.old-*" -File | Remove-Item -Force -ErrorAction SilentlyContinue
    }
    # Overlay icons, also when the extension is not registered, so registering later finds them.
    $icons = Join-Path $dest 'icons'
    New-Item -ItemType Directory -Force $icons | Out-Null
    Get-ChildItem $folders.Icons -Filter '*.ico' |
        ForEach-Object { Copy-Replacing $_.FullName (Join-Path $icons $_.Name) }
    foreach ($n in $OverlayIcons) {
        Get-ChildItem -LiteralPath $icons -Filter "${n}Icon.ico.old-*" -File | Remove-Item -Force -ErrorAction SilentlyContinue
    }
    # `koopagit` command, like the macOS and Linux installs.
    Set-Content (Join-Path $dest 'koopagit.cmd') '@"%~dp0koopagit-proc.exe" %*' -Encoding ASCII
    # The installer itself: the Add/Remove Programs entry runs it to uninstall.
    $target = Join-Path $dest 'install.ps1'
    if ([IO.Path]::GetFullPath($installer) -ne [IO.Path]::GetFullPath($target)) { Copy-Replacing $installer $target }
    Ok "Copied the program files to $dest"
    Register-Installation $dest $scope

    if ($register) {
        $dll = Join-Path $dest 'koopagit_explorer.dll'
        if ($scope -eq 'user') {
            Invoke-Regsvr32 @('/s', '/n', '/i:user', $dll)
            Ok 'Registered the Explorer extension for you'
            if (Test-MachineRegistered) {
                Warn 'An earlier install registered the Explorer extension for all users; run this installer with -Uninstall as administrator to remove it.'
            }
        } else {
            Invoke-Regsvr32 @('/s', $dll)
            Ok 'Registered the Explorer extension for every user'
        }
        Restart-Explorer
        Ok 'Restarted Explorer'
    }
}

# Remove one scope's registration with the DLL in $dest. Returns whether it
# was removed. A missing DLL is reported, and the uninstall goes on.
function Unregister-Explorer($dest, [string]$scope) {
    $registered = if ($scope -eq 'user') { Test-UserRegistered } else { Test-MachineRegistered }
    if (-not $registered) { return $false }
    $dll = Join-Path $dest 'koopagit_explorer.dll'
    if (-not (Test-Path $dll)) {
        Warn "Cannot unregister the Explorer extension: $dll is missing. Install KoopaGit again, then run -Uninstall."
        return $false
    }
    if ($scope -eq 'user') { Invoke-Regsvr32 @('/s', '/u', '/n', '/i:user', $dll) }
    else { Invoke-Regsvr32 @('/s', '/u', $dll) }
    Ok $(if ($scope -eq 'user') { 'Unregistered the Explorer extension for you' } else { 'Unregistered the Explorer extension for every user' })
    return $true
}

# The uninstall step that may need admin rights: the every-user registration,
# Add/Remove Programs entry and Start Menu shortcuts, and the files. The
# current user's are removed by the non-elevated process.
function Uninstall-Files($dest) {
    if (Unregister-Explorer $dest 'machine') { Restart-Explorer }
    if (-not (Test-Path -LiteralPath $dest)) { Unregister-Installation 'machine' $dest; return }
    # The programs first. The installer and the Add/Remove Programs entry go
    # only when nothing is left, so the uninstall can be run again.
    $installer = Join-Path $dest 'install.ps1'
    $left = @()
    foreach ($p in @(Get-KoopaGitFiles $dest | Where-Object { $_ -ne $installer })) {
        try { Remove-Item -LiteralPath $p -Force }
        catch {
            $name = Split-Path $p -Leaf
            $isBinary = $false
            foreach ($b in $Binaries) { if ($name.StartsWith($b)) { $isBinary = $true } }
            if ($isBinary) {
                $moved = "{0}.old-{1}" -f $p, [DateTime]::Now.Ticks
                try { Rename-Item -LiteralPath $p -NewName (Split-Path $moved -Leaf); $left += $moved }
                catch { $left += $p }
            } else { $left += $p }
        }
    }
    if ($left.Count -eq 0) {
        if (Test-Path -LiteralPath $installer -PathType Leaf) {
            try { Remove-Item -LiteralPath $installer -Force } catch { $left += $installer }
        }
        Unregister-Installation 'machine' $dest
    }
    $icons = Join-Path $dest 'icons'
    if ((Test-Path -LiteralPath $icons) -and -not (Get-ChildItem -LiteralPath $icons -Force)) {
        Remove-Item -LiteralPath $icons
    }
    $rest = @(Get-ChildItem -LiteralPath $dest -Force)
    if ($rest.Count -eq 0) {
        Remove-Item -LiteralPath $dest
        Ok "Removed $dest"
    } elseif ($left.Count -eq 0) {
        Ok "Removed KoopaGit's files from $dest"
        Info 'Kept the folder: it holds other files.'
    }
    if ($left.Count -gt 0) {
        Warn "Could not remove some of KoopaGit's files (Explorer may still have the DLL loaded):"
        foreach ($f in $left) { Info $f }
        Info 'Close KoopaGit''s windows (or restart Explorer or sign out), then uninstall KoopaGit again:'
        Info 'Settings > Apps > KoopaGit, or install.ps1 -Uninstall.'
    }
}

# Run a step elevated: inline if we already are, otherwise in a new elevated
# PowerShell (one UAC prompt) whose output is copied back here.
function Invoke-Elevated([string]$stepName, [bool]$register) {
    if (Test-Admin) {
        if ($stepName -eq 'install') { Install-Files $script:From (Get-InstallerPath) $script:Dest $register $script:Scope }
        else { Uninstall-Files $script:Dest }
        return
    }
    $logFile = Join-Path $env:TEMP "koopagit-$stepName-$PID.log"
    $exe = (Get-Process -Id $PID).Path
    # The elevated uninstall removes <dest>\install.ps1, so it runs a copy.
    $ps1 = Get-InstallerPath
    $copy = $null
    if ($stepName -eq 'uninstall') {
        $copy = Join-Path $env:TEMP "koopagit-uninstall-$PID.ps1"
        Copy-Item -LiteralPath $ps1 $copy -Force
        $ps1 = $copy
    }
    $argLine = "-NoProfile -ExecutionPolicy Bypass -File `"$ps1`" -ElevatedStep $stepName -Dest `"$script:Dest`" -Log `"$logFile`""
    if ($stepName -eq 'install') { $argLine += " -Source `"$script:From`" -RegisterScope $script:Scope" }
    if ($register) { $argLine += ' -Explorer' }
    Note 'Windows asks for administrator rights (UAC) for this step.'
    try {
        try { $p = Start-Process $exe -ArgumentList $argLine -Verb RunAs -WindowStyle Hidden -PassThru }
        catch { Fail 'administrator rights were refused' }
        $null = $p.Handle
        $label = if ($stepName -eq 'install') { "Installing into $script:Dest" } else { "Removing KoopaGit from $script:Dest" }
        if ($Fancy) { $code = Wait-Task $label $p '' 0 $false } else { $p.WaitForExit(); $code = $p.ExitCode }
    } finally {
        if ($copy) { Remove-Item -LiteralPath $copy -Force -ErrorAction SilentlyContinue }
    }
    if (Test-Path $logFile) {
        Get-Content $logFile | Where-Object { $_ -match '^\s+\S ' } | ForEach-Object { Write-Host $_ }
        Remove-Item $logFile -ErrorAction SilentlyContinue
    }
    if ($code -ne 0) { Fail "the elevated $stepName step failed (exit code $code)" }
}

if ($ElevatedStep) {
    if ($Log) { Start-Transcript -Path $Log -Force | Out-Null }
    $code = 0
    try {
        if ($ElevatedStep -eq 'install') { Install-Files $Source $PSCommandPath $Dest ([bool]$Explorer) $RegisterScope }
        elseif ($ElevatedStep -eq 'uninstall') { Uninstall-Files $Dest }
    } catch {
        Bad $_.Exception.Message
        $code = 1
    }
    if ($Log) { Stop-Transcript | Out-Null }
    exit $code
}

# ---------------------------------------------------------------- checks

$script:Missing = @()
$script:Passed = 0
function Need($what) { $script:Missing += $what }
function Is-Missing($what) { $script:Missing -contains $what }
function Pass($m) { Ok $m; $script:Passed++ }

$DefaultSrc = if ($env:KOOPAGIT_SRC) { $env:KOOPAGIT_SRC } else { Join-Path $env:LOCALAPPDATA 'KoopaGit\src' }
if (Test-Checkout $PSScriptRoot) { $script:Src = $PSScriptRoot }
elseif (Test-Checkout (Get-Location).Path) { $script:Src = (Get-Location).Path }
else { $script:Src = $DefaultSrc }

$os = [Environment]::OSVersion.Version
$script:PlatformLabel = "Windows $($os.Major).$($os.Minor) build $($os.Build) ($Arch)"

# The installer that is installed into the install folder and run elevated:
# this file, or (under `irm | iex`) the installed one or the checkout's.
function Get-InstallerPath {
    if ($PSCommandPath) { return $PSCommandPath }
    $installed = if ($script:Dest) { Join-Path $script:Dest 'install.ps1' } else { '' }
    if ($Uninstall -and $installed -and (Test-Path -LiteralPath $installed -PathType Leaf)) { return $installed }
    return Join-Path $script:Src 'install.ps1'
}

# ---------------------------------------------------------------- install method

# $script:Method: archive (this script sits in an extracted release archive),
# prebuilt (download one) or source. $script:Release is the version of the
# archive; for a build from source, $script:SourceReason says why, and
# $script:Fallback is the line printed when it is a fallback.
$script:Method = 'source'
$script:Release = ''
$script:SourceReason = ''
$script:Fallback = ''
$script:Prebuilt = $false
# Where Install-Files takes the programs from: the checkout or this archive.
$script:From = $script:Src

# The release to install: $env:KOOPAGIT_VERSION, or the latest one, read from
# the redirect of releases/latest without following it. $null when there is
# no release.
function Find-Release {
    if ($env:KOOPAGIT_VERSION) { return $env:KOOPAGIT_VERSION }
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    try {
        $req = [Net.HttpWebRequest]::Create("$ReleasesUrl/latest")
        $req.Method = 'HEAD'
        $req.AllowAutoRedirect = $false
        $req.UserAgent = 'koopagit-installer'
        $resp = $req.GetResponse()
        try { return Get-ReleaseFromLocation $resp.Headers['Location'] } finally { $resp.Close() }
    } catch {
        Write-Verbose "No release found: $($_.Exception.Message)"
        return $null
    }
}

function Select-InstallMethod {
    if (Test-Archive $PSScriptRoot) {
        $script:Method = 'archive'
        $script:Release = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'VERSION') -TotalCount 1).Trim()
        $script:From = $PSScriptRoot
    } elseif ($FromSource) {
        $script:SourceReason = '-FromSource'
    } elseif ((Test-Checkout $PSScriptRoot) -or (Test-Checkout (Get-Location).Path)) {
        $script:SourceReason = 'a source checkout'
    } elseif ($Arch -ne 'AMD64') {
        # Explorer is an ARM64 process there and cannot load the x64 extension.
        $script:Fallback = "No prebuilt KoopaGit for Windows $Arch"
        $script:SourceReason = "no prebuilt KoopaGit for Windows $Arch"
    } else {
        $script:Release = Find-Release
        if ($script:Release) { $script:Method = 'prebuilt' }
        else {
            $script:Fallback = 'No KoopaGit release is published yet'
            $script:SourceReason = 'no KoopaGit release is published yet'
        }
    }
    $script:Prebuilt = $script:Method -ne 'source'
    if ($script:Prebuilt) { $script:Steps = @('Check', 'Setup', 'Prepare', 'Install', 'Finish') }
}

function Get-MethodLine {
    switch ($script:Method) {
        'archive' { "Install method: this archive (KoopaGit $script:Release)" }
        'prebuilt' { "Install method: prebuilt KoopaGit $script:Release ($ArchivePlatform)" }
        default { "Install method: build from source ($script:SourceReason)" }
    }
}

# The installed koopagit-proc.exe's version (the last word of --version), or
# $null when none is installed.
function Get-InstalledVersion {
    $d = if ($DestGiven) { $Dest } else { Get-InstalledDest }
    if (-not $d) { return $null }
    $proc = Join-Path $d 'koopagit-proc.exe'
    if (-not (Test-Path -LiteralPath $proc -PathType Leaf)) { return $null }
    try { $v = & $proc --version 2>$null } catch { return $null }
    if ($LASTEXITCODE -ne 0 -or -not $v) { return $null }
    return ("$v".Trim() -split '\s+')[-1]
}

# Download the release archive and SHA256SUMS, check the archive, extract it,
# and run the installer inside it with this run's arguments. Returns that
# installer's exit code.
function Install-Downloaded {
    $dir = Join-Path $env:TEMP "koopagit-download-$PID"
    $name = "koopagit-$script:Release-$ArchivePlatform"
    $file = "$name.zip"
    $base = "$ReleasesUrl/download/v$script:Release"
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
    New-Item -ItemType Directory -Force $dir | Out-Null
    try {
        Write-Host "Downloading KoopaGit $script:Release for $ArchivePlatform..."
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        foreach ($f in $file, 'SHA256SUMS') {
            try { Invoke-WebRequest "$base/$f" -OutFile (Join-Path $dir $f) -UseBasicParsing }
            catch { Fail "cannot download $base/$f. Run the installer with -FromSource to build KoopaGit instead." }
        }
        $want = Get-ChecksumFor @(Get-Content -LiteralPath (Join-Path $dir 'SHA256SUMS')) $file
        $have = (Get-FileHash -LiteralPath (Join-Path $dir $file) -Algorithm SHA256).Hash.ToLowerInvariant()
        if (-not $want -or $want -ne $have) { Fail "the download of $file does not match its checksum in SHA256SUMS" }
        Expand-Archive -LiteralPath (Join-Path $dir $file) -DestinationPath $dir -Force
        $installer = Join-Path $dir "$name\install.ps1"
        if (-not (Test-Path -LiteralPath $installer)) { Fail "$file holds no $name\install.ps1" }
        # In this console, so its wizard draws here; not `&`, whose output
        # would become this function's return value.
        $exe = (Get-Process -Id $PID).Path
        $argv = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $installer) + @(Get-ForwardedArguments $PSBoundParametersAtStart)
        $p = Start-Process $exe -ArgumentList (Join-Arguments $argv) -NoNewWindow -PassThru
        $null = $p.Handle # keeps ExitCode available after exit
        $p.WaitForExit()
        return $p.ExitCode
    } finally {
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

function Invoke-Checks {
    $script:Missing = @()
    $script:Passed = 0
    Update-SessionPath

    if ($os.Major -ge 10) { Pass $script:PlatformLabel }
    else { Bad "Windows $os (KoopaGit needs Windows 10 or 11)"; Need 'windows' }

    if (Test-Command winget) { Pass 'winget' }
    else { Warn 'winget not found: missing tools must be installed by hand'; Need 'winget' }

    if (Test-Command git) { Pass (git --version) }
    else { Bad 'Git not installed'; Need 'git' }

    if (-not (Is-Missing 'git')) {
        $name = git config --global user.name
        $email = git config --global user.email
        if ($name -and $email) { Pass "git identity: $name <$email>" }
        else { Warn 'git user.name / user.email not set (needed to commit)'; Need 'identity' }
    }

    # A prebuilt install needs no build tools, Rust or source.
    if (-not $script:Prebuilt) {
        $vc = Get-VcTools
        if ($vc) { Pass 'Visual Studio C++ build tools' }
        else { Bad 'Visual Studio C++ build tools not installed (needed by Rust)'; Need 'vctools' }

        $rust = Get-RustVersion
        if (-not $rust) { Bad "Rust not installed (needs $MinRust or newer)"; Need 'rust' }
        elseif ($rust -lt $MinRust) { Bad "Rust $rust is too old (needs $MinRust or newer)"; Need 'rust_old' }
        else {
            $hostTriple = Get-RustHost
            if ($hostTriple -like '*-msvc') { Pass "Rust $rust ($hostTriple)" }
            else { Bad "Rust $rust uses the $hostTriple toolchain; KoopaGit needs MSVC"; Need 'rust_msvc' }
        }

        # The release build (Slint's generated code especially) needs a lot of
        # memory per rustc process; cap the parallel jobs at one per 3 GiB.
        $memGiB = [int][math]::Floor((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB)
        $cpus = [Environment]::ProcessorCount
        if ($env:CARGO_BUILD_JOBS) { Pass "$memGiB GiB RAM, $cpus CPUs (CARGO_BUILD_JOBS=$env:CARGO_BUILD_JOBS)" }
        else {
            $jobs = [math]::Max(1, [math]::Floor($memGiB / 3))
            if ($jobs -lt $cpus) {
                $env:CARGO_BUILD_JOBS = "$jobs"
                Pass "$memGiB GiB RAM, $cpus CPUs: building with $jobs parallel jobs to avoid running out of memory"
            } else { Pass "$memGiB GiB RAM, $cpus CPUs" }
            if ($memGiB -lt 4) { Warn 'Less than 4 GiB RAM: the build may still run out of memory' }
        }

        if (Test-Checkout $script:Src) {
            $rev = if (Test-Path "$script:Src\.git") { git -C $script:Src log -1 --format='%h %s' } else { 'not a git checkout' }
            Pass "Source: $(Format-Path $script:Src) ($rev)"
        } else { Warn "Source: not downloaded yet ($(Format-Path $script:Src))"; Need 'source' }
    }

    $installed = Get-InstalledDest
    if ($installed) {
        $upd = if (-not $Check) { ' (will be updated)' } else { '' }
        Ok "Installed: $(& (Join-Path $installed 'koopagit-proc.exe') --version) in $installed$upd"
    }
    if (Test-ExplorerRegistered) { Ok 'Explorer extension registered' }
}

# ---------------------------------------------------------------- setup

# The recommended setup; Customize changes these. With -Update, the existing
# setup instead: the installed folder, and no PATH change.
function Set-Recommended {
    $installed = Get-InstalledDest
    $script:Dest = Resolve-InstallFolder $(if ($DestGiven) { $Dest } elseif ($installed) { $installed } else { $ProgramFilesDest })
    if ($Update -and -not (Test-Path (Join-Path $script:Dest 'koopagit-proc.exe'))) {
        Fail 'KoopaGit is not installed; run the installer without -Update'
    }
    $script:Register = [bool]$Explorer -or (Test-ExplorerRegistered)
    $script:AddPath = (-not $Update) -and -not (Test-OnUserPath $script:Dest)
}

# What the prepare step will install, in words.
function Get-PrereqPlan {
    $p = @()
    if (Is-Missing 'git') { $p += 'Git for Windows (winget)' }
    if (Is-Missing 'vctools') { $p += 'Visual Studio C++ Build Tools (winget, a few GB)' }
    if (Is-Missing 'rust') { $p += 'Rust (rustup)' }
    if ((Is-Missing 'rust_old') -or (Is-Missing 'rust_msvc')) { $p += 'current Rust MSVC toolchain (rustup)' }
    if (Is-Missing 'source') { $p += "KoopaGit's source" }
    return ($p -join ', ')
}

function Write-PlanRow([string]$name, [string]$value) {
    Write-Host ('    ' + $name.PadRight(14)) -NoNewline -ForegroundColor DarkGray
    Write-Host " $value"
}

function Show-Plan {
    $pre = Get-PrereqPlan
    Write-PlanRow 'Prerequisites' $(if ($pre) { $pre } else { 'all present' })
    Write-PlanRow 'Install to' $script:Dest
    Write-PlanRow 'Command' "koopagit (koopagit.cmd in the install folder)"
    Write-PlanRow 'PATH' $(if ($script:AddPath) { 'add the install folder to your PATH' } elseif (Test-OnUserPath $script:Dest) { 'already set' } else { 'leave alone' })
    Write-PlanRow 'Explorer' $(if ($script:Register) { 'register the extension (experimental; Explorer restarts)' } else { 'not registered (experimental)' })
    if (-not (Test-Writable $script:Dest)) {
        Write-PlanRow 'Admin' $(if ($script:Register) { 'one UAC prompt, for installing and registering' } else { 'one UAC prompt, for installing' })
    }
    if ($script:Prebuilt) { Write-PlanRow 'Version' "KoopaGit $script:Release (prebuilt)" }
    elseif (Test-Checkout $script:Src) { Write-PlanRow 'Source' (Format-Path $script:Src) }
    else { Write-PlanRow 'Source' "download to $(Format-Path $script:Src)" }
}

function Invoke-Customize {
    Show-Screen 2 'Customize'

    Title 'Install location'
    Note 'The folder KoopaGit''s programs are installed into.'
    $items = @("$ProgramFilesDest|for everyone on this PC (asks for admin rights)",
        "$UserDest|only for you, no admin rights needed",
        'Other folder...|type a path')
    $sel = if ($script:Dest -eq $ProgramFilesDest) { 1 } elseif ($script:Dest -eq $UserDest) { 2 } else { 3 }
    switch (Select-Menu $sel $items) {
        1 { $script:Dest = $ProgramFilesDest }
        2 { $script:Dest = $UserDest }
        3 { $script:Dest = Resolve-InstallFolder (Ask 'Folder' $script:Dest) }
    }

    Title 'Explorer context menu'
    Note 'Experimental: the extension has never been loaded into Explorer. If it'
    Note 'misbehaves, run this installer with -Uninstall (Explorer restarts).'
    $sel = if ($script:Register) { 2 } else { 1 }
    $script:Register = (Select-Menu $sel @("Don't register it|recommended for now",
            'Register it|adds the KoopaGit menu; Explorer restarts')) -eq 2

    $script:AddPath = $false
    if (-not (Test-OnUserPath $script:Dest)) {
        Title 'PATH'
        Note 'Adding the install folder to your PATH makes the koopagit command work in any terminal.'
        $script:AddPath = (Select-Menu 1 @('Add it|recommended', 'Leave PATH alone|')) -eq 1
    }
}

function Request-Identity {
    if ((git config --global user.name) -and (git config --global user.email)) { return }
    if ($Yes) { return }
    Title 'Your git identity'
    Note "Like TortoiseGit's first-start wizard: commits need a name and an email."
    Note 'Leave empty to skip.'
    $n = Ask 'Name' "$(git config --global user.name)"
    if ($n) { git config --global user.name $n }
    $e = Ask 'Email' "$(git config --global user.email)"
    if ($e) { git config --global user.email $e }
}

# ---------------------------------------------------------------- prepare

function Install-Rustup {
    $url = if ($Arch -eq 'ARM64') { 'https://win.rustup.rs/aarch64' } else { 'https://win.rustup.rs/x86_64' }
    $dir = Join-Path $env:TEMP "koopagit-rustup-$PID"
    New-Item -ItemType Directory -Force $dir | Out-Null
    $exe = Join-Path $dir 'rustup-init.exe'
    Note "Downloading $url"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest $url -OutFile $exe -UseBasicParsing
    Invoke-Task 'Installing Rust (rustup)' $exe @('-y', '--profile', 'minimal', '--default-toolchain', 'stable')
    Remove-Item -Recurse -Force $dir
    Update-SessionPath
}

function Install-WithWinget([string]$label, [string]$id, [string[]]$extra = @()) {
    if (Is-Missing 'winget') { Fail "winget is not available; install $id by hand and run this installer again" }
    Invoke-Task $label winget (@('install', '--id', $id, '-e', '--source', 'winget',
            '--accept-package-agreements', '--accept-source-agreements') + $extra)
    Update-SessionPath
}

function Invoke-Prepare {
    if (Is-Missing 'windows') { Fail 'KoopaGit needs Windows 10 or 11' }
    if (-not (Get-PrereqPlan)) { Ok 'Everything needed is already installed' }

    if (Is-Missing 'git') {
        if (-not (Confirm-Choice 'Install Git for Windows with winget?')) { Fail 'Git is required (https://gitforwindows.org/)' }
        Install-WithWinget 'Installing Git for Windows' 'Git.Git'
        if (-not (Test-Command git)) { Fail 'git is still not on PATH; open a new PowerShell and run this installer again' }
    }

    if (Is-Missing 'vctools') {
        Note 'Rust needs the MSVC linker and the Windows SDK. The download is a few GB.'
        if (-not (Confirm-Choice 'Install the Visual Studio 2022 Build Tools with winget?')) {
            Fail 'the Visual Studio C++ Build Tools are required'
        }
        Install-WithWinget 'Installing the Visual Studio C++ Build Tools' 'Microsoft.VisualStudio.2022.BuildTools' @('--override',
            '--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended')
        if (-not (Get-VcTools)) { Fail 'the C++ build tools are still missing; add "Desktop development with C++" in the Visual Studio Installer' }
    }

    if ((Is-Missing 'rust') -or (((Is-Missing 'rust_old') -or (Is-Missing 'rust_msvc')) -and -not (Test-Command rustup))) {
        Note 'Rust is installed per user with rustup (https://rustup.rs) into ~\.cargo.'
        if (-not (Confirm-Choice 'Install Rust with rustup?')) { Fail "Rust $MinRust or newer is required" }
        Install-Rustup
    } elseif ((Is-Missing 'rust_old') -or (Is-Missing 'rust_msvc')) {
        if (-not (Confirm-Choice 'Switch to the latest stable MSVC toolchain (rustup default stable-msvc)?')) {
            Fail "Rust $MinRust or newer (MSVC) is required"
        }
        Invoke-Task 'Updating Rust' rustup @('update', 'stable-msvc')
        Invoke-Native rustup @('default', 'stable-msvc')
    }
    # A prebuilt install needs neither Rust nor the source.
    if ($script:Prebuilt) { return }
    $rust = Get-RustVersion
    if (-not $rust -or $rust -lt $MinRust) { Fail "Rust $MinRust or newer is still not available; open a new PowerShell and retry" }

    if (Is-Missing 'source') {
        if (-not (Confirm-Choice "Download KoopaGit's source into $(Format-Path $script:Src)?")) { Fail 'no source checkout' }
        New-Item -ItemType Directory -Force (Split-Path $script:Src) | Out-Null
        Invoke-Task 'Downloading the source' git @('clone', $RepoUrl, $script:Src)
    } elseif ($script:Src -eq $DefaultSrc -and (Test-Path "$script:Src\.git")) {
        # Only update the checkout this script cloned, never a developer's own.
        Invoke-Task 'Updating the source (git pull)' git @('-C', $script:Src, 'pull', '--ff-only')
    }
}

# ---------------------------------------------------------------- user PATH

function Get-UserPath { [Environment]::GetEnvironmentVariable('Path', 'User') }
function Test-OnUserPath($dir) { [bool]((Get-UserPath) -split ';' | Where-Object { $_.TrimEnd('\') -ieq $dir.TrimEnd('\') }) }

function Add-UserPath($dir) {
    if (Test-OnUserPath $dir) { return }
    $p = Get-UserPath
    $new = if ($p) { "$($p.TrimEnd(';'));$dir" } else { $dir }
    [Environment]::SetEnvironmentVariable('Path', $new, 'User')
    $env:Path = "$env:Path;$dir"
    Ok "Added $dir to your PATH (new terminals pick it up)"
}

function Remove-UserPath($dir) {
    if (-not (Test-OnUserPath $dir)) { return }
    $new = ((Get-UserPath) -split ';' | Where-Object { $_ -and $_.TrimEnd('\') -ine $dir.TrimEnd('\') }) -join ';'
    [Environment]::SetEnvironmentVariable('Path', $new, 'User')
    Ok "Removed $dir from your PATH"
}

# ---------------------------------------------------------------- main

function Invoke-Install {
    New-Item -ItemType Directory -Force $LogDir | Out-Null
    Set-Content $LogFile ''

    # 1. Check
    Show-Screen 1 'Checking your system'
    Invoke-Checks
    Set-Recommended

    # 2. Setup
    Show-Screen 2 'Choose a setup'
    $pre = Get-PrereqPlan
    if ($pre) { Warn "$script:Passed checks passed; still needed: $pre" } else { Ok "$script:Passed checks passed" }
    Title 'Recommended setup'
    Show-Plan
    Write-Host ''
    switch (Select-Menu 1 @('Install|use the recommended setup above',
            'Customize...|choose the install location and each option', 'Cancel|')) {
        1 { $script:Auto = $true }
        2 {
            Invoke-Customize
            Show-Screen 2 'Review'
            Show-Plan
            Write-Host ''
            if ((Select-Menu 1 @('Install|with these settings', 'Cancel|')) -ne 1) { return }
        }
        default { return }
    }
    Request-Identity

    # 3. Prepare
    Show-Screen 3 'Preparing'
    Invoke-Prepare

    # 4. Build (a build from source only)
    if (-not $script:Prebuilt) {
        Show-Screen 4 'Building KoopaGit'
        Note 'The first build takes a few minutes; later updates are much faster.'
        Write-Host ''
        $pkgs = @()
        foreach ($c in $Crates) { $pkgs += '-p', $c }
        $totals = @(0, 0)
        try {
            $tree = @(cargo tree --locked -e normal,build --prefix none --manifest-path "$script:Src\Cargo.toml" @pkgs 2>$null |
                    ForEach-Object { $_ -replace ' \(\*\)$', '' -replace ' \(proc-macro\)$', '' } | Sort-Object -Unique)
            $ws = @($tree | Where-Object { $_.Contains("($script:Src\") }).Count
            $totals = @(($tree.Count - $ws), $ws)
        } catch { Write-Verbose 'No package count; the progress bar has no total.' }
        Invoke-Task 'Compiling' cargo (@('build', '--release', '--locked', '--manifest-path', "$script:Src\Cargo.toml") + $pkgs) -Totals $totals -Build
    }
    # A prebuilt install has no Build step.
    $stepInstall = if ($script:Prebuilt) { 4 } else { 5 }

    # 5. Install
    Show-Screen $stepInstall 'Installing'
    $script:Scope = Get-RegisterScope $script:Dest
    $needAdmin = -not (Test-Writable $script:Dest)
    if ($needAdmin) { Invoke-Elevated 'install' $script:Register }
    else { Install-Files $script:From (Get-InstallerPath) $script:Dest $script:Register $script:Scope }
    if ($script:AddPath) { Add-UserPath $script:Dest }

    # 6. Finish
    Show-Screen ($stepInstall + 1) 'Checking the installation'
    $failed = $false
    $proc = Join-Path $script:Dest 'koopagit-proc.exe'
    $v = & $proc --version
    if ($LASTEXITCODE -eq 0) { Ok "$v runs" } else { Bad "$proc does not run"; $failed = $true }
    if (Test-Path (Join-Path $script:Dest 'koopagit.cmd')) { Ok "koopagit command: $script:Dest\koopagit.cmd" }
    if (Test-Path (Get-UninstallKeyPath $script:Scope)) { Ok 'Listed in Apps (Add/Remove Programs)' }
    else { Bad 'The Add/Remove Programs entry is missing'; $failed = $true }
    if ($script:Register) {
        if (Test-ExplorerRegistered) { Ok 'Explorer extension registered' }
        else { Bad 'Explorer extension is not registered'; $failed = $true }
    }
    if ($failed) { Fail 'the installation finished with problems (see above); run with -Check for details' }

    Write-Host ''
    Write-Host '  KoopaGit is installed.' -ForegroundColor Green
    Write-Host ''
    if ($script:Register) { Info 'Right-click inside a repository in Explorer (Windows 11: Show more options).' }
    if ($script:AddPath) { Info 'Open a new terminal to pick up the PATH change.' }
    Info 'From a terminal:  koopagit log   |   koopagit commit   |   koopagit help'
    Info 'Update by running this installer again; remove with -Uninstall.'
    Note "Log: $LogFile"
    Write-Host ''
}

function Invoke-Uninstall {
    $script:Steps = @('Confirm', 'Remove', 'Finish')
    New-Item -ItemType Directory -Force $LogDir | Out-Null
    Show-Screen 1 'Uninstall KoopaGit'
    $installed = Get-InstalledDest
    $script:Dest = Resolve-InstallFolder $(if ($DestGiven) { $Dest } elseif ($installed) { $installed } else { $ProgramFilesDest })
    $entries = @('user', 'machine' | Where-Object { Test-SameFolder (Get-RegisteredDest $_) $script:Dest })
    if (-not @(Get-KoopaGitFiles $script:Dest) -and -not (Test-ExplorerRegistered) -and -not $entries) {
        Info "KoopaGit is not installed in $script:Dest."
        return
    }
    $needAdmin = (Test-MachineRegistered) -or ($entries -contains 'machine') -or
        ((Test-Path $script:Dest) -and -not (Test-Writable $script:Dest))
    # Decided before anything is shown, asked or removed: Invoke-Elevated runs a
    # copy of the installer, and under `irm | iex` there may be none to copy.
    if ($needAdmin -and -not (Test-Admin) -and -not (Test-Path -LiteralPath (Get-InstallerPath) -PathType Leaf)) {
        Fail ("cannot remove KoopaGit from ${script:Dest}: it needs administrator rights, and this run has no installer file to run as administrator. " +
            "Run $script:Dest\install.ps1 -Uninstall, or uninstall KoopaGit in Settings > Apps. " +
            'If neither is there, save the installer with `irm https://raw.githubusercontent.com/ClaveConsulting/koopagit/main/install.ps1 -OutFile install.ps1` ' +
            "and run ``.\install.ps1 -Uninstall -Dest `"$script:Dest`"``.")
    }
    Info "KoopaGit's files in $script:Dest"
    if (Test-ExplorerRegistered) { Info 'The Explorer extension' }
    if ($entries) { Info 'The Add/Remove Programs entry and the Start Menu shortcuts' }
    Write-Host ''
    if ((Select-Menu 1 @('Remove KoopaGit|', 'Cancel|')) -ne 1) { return }
    $settings = Join-Path $env:APPDATA 'koopagit'
    $dropSettings = $false
    if (Test-Path $settings) {
        Title "Your settings  ($settings)"
        $dropSettings = (Select-Menu 1 @('Keep them|in case you reinstall', 'Delete them|')) -eq 2
    }

    Show-Screen 2 'Removing KoopaGit'
    # The current user's registration first, from this (non-elevated) process:
    # an elevated process may run as another user.
    if (Unregister-Explorer $script:Dest 'user') { Restart-Explorer }
    if ($needAdmin) { Invoke-Elevated 'uninstall' $false } else { Uninstall-Files $script:Dest }
    # Your entry and shortcuts, once the files are gone (see Uninstall-Files).
    if (-not @(Get-KoopaGitFiles $script:Dest)) { Unregister-Installation 'user' $script:Dest }
    Remove-UserPath $script:Dest
    if ($dropSettings) { Remove-Item -Recurse -Force $settings; Ok "Removed $settings" }
    # The folder `koopagit update` builds in: a full build, made again by the next update.
    $updateDir = Join-Path $env:LOCALAPPDATA 'KoopaGit\update'
    if (Test-Path -LiteralPath $updateDir) {
        try { Remove-Item -LiteralPath $updateDir -Recurse -Force -ErrorAction Stop; Ok "Removed $updateDir" }
        catch { Warn "Could not remove $updateDir ($($_.Exception.Message)). Delete it yourself." }
    }

    Show-Screen 3 'Done'
    Write-Host '  KoopaGit is removed.' -ForegroundColor Green
    Write-Host ''
}

$exitCode = 0
try {
    if (-not $Uninstall) { Select-InstallMethod }
    if ($Check) {
        Write-Host "KoopaGit setup ($script:PlatformLabel): checking" -ForegroundColor White
        Write-Host ''
        Write-Host (Get-MethodLine)
        Invoke-Checks
        # The git identity and the checkout are optional or fetched later.
        $blocking = $script:Missing | Where-Object { $_ -notin 'identity', 'source', 'winget' }
        Write-Host ''
        if ($blocking) {
            Write-Host "Missing: $($blocking -join ' '). Run .\install.ps1 to install them."
            $exitCode = 1
        } elseif ($script:Prebuilt) { Write-Host 'Everything needed to install KoopaGit is present.' }
        else { Write-Host 'Everything needed to build and install KoopaGit is present.' }
    } elseif ($Uninstall) { Invoke-Uninstall }
    elseif ($Update -and $script:Prebuilt -and (Get-InstalledVersion) -eq $script:Release) {
        # Checked before any download or copy.
        Write-Host "KoopaGit is already up to date ($script:Release)."
    } elseif ($script:Method -eq 'prebuilt') { $exitCode = Install-Downloaded }
    else {
        if ($script:Fallback) { Write-Host "$script:Fallback; building from source." }
        Invoke-Install
    }
} catch {
    Write-Host ''
    Write-Host "  error: $($_.Exception.Message)" -ForegroundColor Red
    if (Test-Path $LogFile) { Write-Host "  Full log: $LogFile" }
    $exitCode = 1
}
if ($PauseAtEnd) {
    Write-Host ''
    Write-Host 'Press Enter to close this window.'
    [void](Read-Host)
}
# Exit only when run as a file; under `irm | iex` exit would close the window.
if ($PSCommandPath) { exit $exitCode }
