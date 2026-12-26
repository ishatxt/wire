<#
.SYNOPSIS
    Interactive installer, updater, and uninstaller for wire v3.0.0 on Windows.
.EXAMPLE
    irm https://raw.githubusercontent.com/ishatxt/wire/main/install.ps1 | iex
.EXAMPLE
    .\install.ps1 -Install
#>
[CmdletBinding()]
param(
    [switch]$Install,
    [switch]$Update,
    [switch]$Uninstall,
    [string]$Repo = $(if ($env:WIRE_REPO) { $env:WIRE_REPO } else { "ishatxt/wire" }),
    [string]$InstallDir = $(if ($env:WIRE_INSTALL_DIR) { $env:WIRE_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "wire\bin" })
)

$ErrorActionPreference = "Stop"
$InstallerVersion = "3.0.0"

function Write-Banner {
    Write-Host ""
    Write-Host "  ██╗    ██╗  " -ForegroundColor DarkYellow -NoNewline
    Write-Host "wire " -ForegroundColor White -NoNewline
    Write-Host "v$InstallerVersion" -ForegroundColor DarkGray
    Write-Host "  ██║    ██║  " -ForegroundColor DarkYellow -NoNewline
    Write-Host "DIRECT OS CONTROL · AT WIRE SPEED" -ForegroundColor DarkGray
    Write-Host "  ██║ █╗ ██║  " -ForegroundColor White -NoNewline
    Write-Host "───────────────────────────────────" -ForegroundColor DarkGray
    Write-Host "  ██║███╗██║  " -ForegroundColor White -NoNewline
    Write-Host "repo: $Repo" -ForegroundColor DarkGray
    Write-Host "  ╚███╔███╔╝  " -ForegroundColor DarkYellow -NoNewline
    Write-Host "dest: $InstallDir" -ForegroundColor DarkGray
    Write-Host "   ╚══╝╚══╝" -ForegroundColor DarkYellow
    Write-Host ""
}

function Write-Step([string]$Msg) { Write-Host "  ▸ " -ForegroundColor DarkYellow -NoNewline; Write-Host $Msg }
function Write-Ok([string]$Msg)   { Write-Host "  ✓ " -ForegroundColor Green -NoNewline; Write-Host $Msg }
function Write-WarnLine([string]$Msg) { Write-Host "  ! " -ForegroundColor Yellow -NoNewline; Write-Host $Msg }

function Get-LatestTag {
    try {
        $resp = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -TimeoutSec 8
        if ($resp.tag_name) { return [string]$resp.tag_name }
    } catch {}
    return "latest"
}

function Get-InstalledVersion([string]$BinPath) {
    if (Test-Path $BinPath) {
        try {
            $out = & $BinPath --version 2>$null
            if ($out -match '([0-9]+\.[0-9]+\.[0-9]+)') { return $Matches[1] }
        } catch {}
    }
    return $null
}

function Install-DesktopShortcut([string]$BinPath) {
    $desktop = [Environment]::GetFolderPath("Desktop")
    if (-not $desktop) { return }
    $lnkPath = Join-Path $desktop "wire.lnk"
    $ws = New-Object -ComObject WScript.Shell
    $sc = $ws.CreateShortcut($lnkPath)
    $sc.TargetPath = $BinPath
    $sc.WorkingDirectory = Split-Path $BinPath
    $sc.Description = "wire — Direct OS Control & MCP Device Controller"
    $sc.Save()
    Write-Ok "Created Desktop shortcut: $lnkPath"
}

function Invoke-WireInstall([bool]$IsUpdate) {
    $BinPath = Join-Path $InstallDir "wire.exe"
    $tag = Get-LatestTag
    $curVer = Get-InstalledVersion $BinPath
    $cleanTag = $tag.TrimStart("v")

    if ($IsUpdate -and $curVer -and $tag -ne "latest" -and $curVer -eq $cleanTag) {
        Write-Ok "Already up to date (wire v$curVer)"
        Write-Host ""
        return
    }

    $Archive = "wire-windows-amd64.zip"
    $BaseUrl = if ($tag -eq "latest") {
        "https://github.com/$Repo/releases/latest/download"
    } else {
        "https://github.com/$Repo/releases/download/$tag"
    }

    $TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("wire-install-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

    try {
        $ZipPath = Join-Path $TempDir $Archive
        Write-Step "Downloading $Archive ($tag)..."
        Invoke-WebRequest -Uri "$BaseUrl/$Archive" -OutFile $ZipPath -UseBasicParsing

        $ChecksumsPath = Join-Path $TempDir "checksums.txt"
        try {
            Invoke-WebRequest -Uri "$BaseUrl/checksums.txt" -OutFile $ChecksumsPath -UseBasicParsing
            $Line = Get-Content $ChecksumsPath | Where-Object { $_ -match "\s$([regex]::Escape($Archive))$" } | Select-Object -First 1
            if ($Line) {
                $Expected = ($Line -split "\s+")[0].ToLowerInvariant()
                $Actual = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($Actual -ne $Expected) {
                    throw "SHA-256 mismatch for $Archive (expected $Expected, got $Actual)."
                }
                Write-Ok "Verified SHA-256 checksum"
            }
        } catch {
            if ($_.Exception.Message -like "SHA-256 mismatch*") { throw }
            Write-WarnLine "checksums.txt unavailable; skipping SHA-256 verification."
        }

        Write-Step "Extracting wire.exe..."
        $ExtractDir = Join-Path $TempDir "extract"
        Expand-Archive -Path $ZipPath -DestinationPath $ExtractDir -Force
        $FoundExe = Get-ChildItem -Path $ExtractDir -Filter "wire.exe" -Recurse | Select-Object -First 1
        if (-not $FoundExe) { throw "Archive did not contain wire.exe." }

        New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
        Copy-Item -Path $FoundExe.FullName -Destination $BinPath -Force

        $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $Entries = if ($UserPath) { $UserPath -split ";" | Where-Object { $_ -ne "" } } else { @() }
        if (-not ($Entries | Where-Object { $_.TrimEnd("\") -ieq $InstallDir.TrimEnd("\") })) {
            [Environment]::SetEnvironmentVariable("Path", ((@($Entries) + $InstallDir) -join ";"), "User")
            $env:Path = "$env:Path;$InstallDir"
            Write-Ok "Added $InstallDir to User PATH"
        }

        if (-not $IsUpdate) {
            $mkShortcut = Read-Host "  Create a Desktop shortcut for wire.exe? [Y/n]"
            if ($mkShortcut -eq "" -or $mkShortcut -match "^[Yy]$") {
                Install-DesktopShortcut $BinPath
            }
        }

        Write-Ok ($(if ($IsUpdate) { "Updated wire at $BinPath" } else { "Installed wire to $BinPath" }))
        Write-Host ""
        Write-Host "  Launch wire:" -ForegroundColor White
        Write-Host "    Double-click the wire shortcut, or run: wire" -ForegroundColor DarkYellow
        Write-Host ""
    }
    finally {
        if (Test-Path $TempDir) { Remove-Item -Path $TempDir -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

function Invoke-WireUninstall {
    $BinPath = Join-Path $InstallDir "wire.exe"
    $Shortcut = Join-Path ([Environment]::GetFolderPath("Desktop")) "wire.lnk"
    foreach ($item in @($BinPath, $Shortcut)) {
        if (Test-Path $item) {
            Remove-Item -Path $item -Force
            Write-Ok "Removed $item"
        }
    }
    $WireHome = Join-Path $env:USERPROFILE ".wire"
    if (Test-Path $WireHome) {
        $ans = Read-Host "  Also delete $WireHome config, vault, and keys? [y/N]"
        if ($ans -match "^[Yy]$") {
            Remove-Item -Path $WireHome -Recurse -Force
            Write-Ok "Removed $WireHome"
        } else {
            Write-Step "Preserved $WireHome config and vault."
        }
    }
    Write-Host ""
}

Write-Banner

if ($Install) {
    Invoke-WireInstall $false
    exit 0
}
if ($Update) {
    Invoke-WireInstall $true
    exit 0
}
if ($Uninstall) {
    Invoke-WireUninstall
    exit 0
}

Write-Host "  ┌────────────────────────────────────────┐" -ForegroundColor DarkGray
Write-Host "  │  " -ForegroundColor DarkGray -NoNewline
Write-Host "[1]" -ForegroundColor DarkYellow -NoNewline
Write-Host " Download & Install wire           " -NoNewline
Write-Host "│" -ForegroundColor DarkGray
Write-Host "  │  " -ForegroundColor DarkGray -NoNewline
Write-Host "[2]" -ForegroundColor DarkYellow -NoNewline
Write-Host " Update wire                       " -NoNewline
Write-Host "│" -ForegroundColor DarkGray
Write-Host "  │  " -ForegroundColor DarkGray -NoNewline
Write-Host "[3]" -ForegroundColor Red -NoNewline
Write-Host " Uninstall wire                    " -NoNewline
Write-Host "│" -ForegroundColor DarkGray
Write-Host "  │  " -ForegroundColor DarkGray -NoNewline
Write-Host "[4]" -ForegroundColor DarkGray -NoNewline
Write-Host " Cancel                            " -NoNewline
Write-Host "│" -ForegroundColor DarkGray
Write-Host "  └────────────────────────────────────────┘" -ForegroundColor DarkGray
Write-Host ""

$choice = Read-Host "  Choose an option [1-4]"
Write-Host ""
switch ($choice) {
    "1" { Invoke-WireInstall $false }
    "2" { Invoke-WireInstall $true }
    "3" { Invoke-WireUninstall }
    default { Write-Host "  Cancelled. No changes made." -ForegroundColor DarkGray; Write-Host "" }
}
