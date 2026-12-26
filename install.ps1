<#
.SYNOPSIS
    Installs or updates wire on Windows from the latest GitHub Release.
.EXAMPLE
    irm https://raw.githubusercontent.com/ishan/wire/main/install.ps1 | iex
.EXAMPLE
    $env:WIRE_REPO = "ishan/wire"; .\install.ps1
#>
[CmdletBinding()]
param(
    [switch]$Update,
    [switch]$Uninstall,
    [string]$Repo = $(if ($env:WIRE_REPO) { $env:WIRE_REPO } else { "ishan/wire" }),
    [string]$InstallDir = $(if ($env:WIRE_INSTALL_DIR) { $env:WIRE_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "wire\bin" })
)

$ErrorActionPreference = "Stop"

function Write-Banner {
    Write-Host ""
    Write-Host "  ◈ wire " -ForegroundColor DarkYellow -NoNewline
    Write-Host "— ultra-fast MCP device controller" -ForegroundColor DarkGray
    Write-Host "  ────────────────────────────────────────────" -ForegroundColor DarkGray
}

function Write-Step([string]$Msg) {
    Write-Host "  ▸ " -ForegroundColor DarkYellow -NoNewline
    Write-Host $Msg
}

function Write-Ok([string]$Msg) {
    Write-Host "  ✓ " -ForegroundColor Green -NoNewline
    Write-Host $Msg
}

function Write-WarnLine([string]$Msg) {
    Write-Host "  ! " -ForegroundColor Yellow -NoNewline
    Write-Host $Msg
}

Write-Banner

$BinPath = Join-Path $InstallDir "wire.exe"

if ($Uninstall) {
    if (Test-Path $BinPath) {
        Remove-Item -Path $BinPath -Force
        Write-Ok "Removed $BinPath"
    } else {
        Write-WarnLine "No wire.exe found at $BinPath"
    }
    Write-Host ""
    Write-Host "  Note: %USERPROFILE%\.wire vault and config were preserved." -ForegroundColor DarkGray
    Write-Host ""
    exit 0
}

if ($Repo -like "*<OWNER>*") {
    Write-WarnLine "Placeholder repository '$Repo' detected. Set `$env:WIRE_REPO = 'ishan/wire' to download a published release."
    throw "Aborted before download."
}

$Archive = "wire-windows-amd64.zip"
$BaseUrl = "https://github.com/$Repo/releases/latest/download"
$ArchiveUrl = "$BaseUrl/$Archive"
$ChecksumsUrl = "$BaseUrl/checksums.txt"

$TempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("wire-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TempDir -Force | Out-Null

try {
    Write-Step "Source repository: $Repo"
    $ZipPath = Join-Path $TempDir $Archive

    Write-Step "Downloading $Archive..."
    Invoke-WebRequest -Uri $ArchiveUrl -OutFile $ZipPath -UseBasicParsing

    $ChecksumsPath = Join-Path $TempDir "checksums.txt"
    try {
        Invoke-WebRequest -Uri $ChecksumsUrl -OutFile $ChecksumsPath -UseBasicParsing
        $Line = Get-Content $ChecksumsPath | Where-Object { $_ -match "\s$([regex]::Escape($Archive))$" } | Select-Object -First 1
        if ($Line) {
            $Expected = ($Line -split "\s+")[0].ToLowerInvariant()
            $Actual = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($Actual -ne $Expected) {
                throw "SHA-256 mismatch for $Archive (expected $Expected, got $Actual)."
            }
            Write-Ok "Verified SHA-256 checksum"
        } else {
            Write-WarnLine "No entry for $Archive in checksums.txt; skipping verification."
        }
    } catch {
        if ($_.Exception.Message -like "SHA-256 mismatch*") {
            throw
        }
        Write-WarnLine "checksums.txt unavailable; skipping SHA-256 verification."
    }

    Write-Step "Extracting wire.exe..."
    $ExtractDir = Join-Path $TempDir "extract"
    Expand-Archive -Path $ZipPath -DestinationPath $ExtractDir -Force

    $FoundExe = Get-ChildItem -Path $ExtractDir -Filter "wire.exe" -Recurse | Select-Object -First 1
    if (-not $FoundExe) {
        throw "Archive did not contain wire.exe."
    }

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    Copy-Item -Path $FoundExe.FullName -Destination $BinPath -Force

    if ($Update) {
        Write-Ok "Updated wire at $BinPath"
    } else {
        Write-Ok "Installed wire to $BinPath"
    }

    # Add install directory to the User PATH if not already present
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $PathEntries = if ($UserPath) { $UserPath -split ";" | Where-Object { $_ -ne "" } } else { @() }
    $NormalizedTarget = $InstallDir.TrimEnd("\")
    $Exists = $PathEntries | Where-Object { $_.TrimEnd("\") -ieq $NormalizedTarget }

    if (-not $Exists) {
        $NewUserPath = (@($PathEntries) + $InstallDir) -join ";"
        [Environment]::SetEnvironmentVariable("Path", $NewUserPath, "User")
        $env:Path = "$env:Path;$InstallDir"
        Write-Ok "Added $InstallDir to your User PATH"
    }

    $VersionOut = & $BinPath --version 2>&1
    Write-Ok "Verified: $VersionOut"

    Write-Host ""
    Write-Host "  Next steps:" -ForegroundColor White
    Write-Host "    wire init; wire start" -ForegroundColor DarkYellow
    Write-Host ""
}
finally {
    if (Test-Path $TempDir) {
        Remove-Item -Path $TempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
