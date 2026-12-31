<#
.SYNOPSIS
    Builds SwiftView release binary, fetches official Sarasa UI TC fonts (SIL OFL 1.1),
    stages portable fonts into target\release\fonts\, and packages a GitHub Release ZIP.
#>
[CmdletBinding()]
param(
    [string]$SarasaVersion = "1.0.44",
    [string]$Version = "",
    [string]$OutputDir = "dist",
    [switch]$SkipBuild,
    [switch]$FontsOnly
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargoToml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
    if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        throw "Could not determine workspace version from Cargo.toml"
    }
}

$FontCacheDir = Join-Path $RepoRoot "target\font-cache"
$ArchiveName = "SarasaUiTC-TTF-$SarasaVersion.7z"
$ArchivePath = Join-Path $FontCacheDir $ArchiveName
$ArchiveUrl = "https://github.com/be5invis/Sarasa-Gothic/releases/download/v$SarasaVersion/$ArchiveName"
$LicensePath = Join-Path $FontCacheDir "OFL-Sarasa-Gothic.txt"
$LicenseUrl = "https://raw.githubusercontent.com/be5invis/Sarasa-Gothic/v$SarasaVersion/LICENSE"
$ReleaseFontsDir = Join-Path $RepoRoot "target\release\fonts"
$RequiredFonts = @("SarasaUiTC-Regular.ttf", "SarasaUiTC-SemiBold.ttf")

New-Item -ItemType Directory -Force -Path $FontCacheDir, $ReleaseFontsDir | Out-Null

function Ensure-Download {
    param([string]$Url, [string]$DestPath)
    if (Test-Path $DestPath) {
        return
    }
    Write-Host "Downloading $Url ..."
    $tmp = "$DestPath.tmp"
    & curl.exe -fL --retry 3 --retry-delay 2 -A "SwiftView-Release-Packager" -o $tmp $Url
    if ($LASTEXITCODE -ne 0) {
        if (Test-Path $tmp) { Remove-Item -Force $tmp }
        throw "Failed to download $Url (exit code $LASTEXITCODE)"
    }
    Move-Item -Force $tmp $DestPath
}

Ensure-Download -Url $ArchiveUrl -DestPath $ArchivePath
Ensure-Download -Url $LicenseUrl -DestPath $LicensePath

$missingFonts = $RequiredFonts | Where-Object { -not (Test-Path (Join-Path $ReleaseFontsDir $_)) }
if ($missingFonts.Count -gt 0) {
    $sevenZip = Get-Command 7z -ErrorAction SilentlyContinue
    if (-not $sevenZip) {
        throw "7z executable is required to extract $ArchiveName (install via 'scoop install 7zip' or 'winget install 7zip.7zip')"
    }
    Write-Host "Extracting $($RequiredFonts -join ', ') to $ReleaseFontsDir ..."
    & $sevenZip.Source e -y "-o$ReleaseFontsDir" $ArchivePath @RequiredFonts | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "7z failed to extract Sarasa UI TC fonts (exit code $LASTEXITCODE)"
    }
}

foreach ($fontFile in $RequiredFonts) {
    $full = Join-Path $ReleaseFontsDir $fontFile
    if (-not (Test-Path $full)) {
        throw "Expected font file not found after extraction: $full"
    }
}
Copy-Item -Force $LicensePath (Join-Path $ReleaseFontsDir "OFL-Sarasa-Gothic.txt")

Write-Host "Staged portable Sarasa UI TC fonts in $ReleaseFontsDir"
if ($FontsOnly) {
    exit 0
}

if (-not $SkipBuild) {
    Write-Host "Building SwiftView v$Version (release) ..."
    & cargo build --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed (exit code $LASTEXITCODE)"
    }
}

$ExePath = Join-Path $RepoRoot "target\release\swiftview.exe"
if (-not (Test-Path $ExePath)) {
    throw "Release binary not found: $ExePath"
}

$OutFullDir = Join-Path $RepoRoot $OutputDir
$StageDir = Join-Path $RepoRoot "target\release-stage\SwiftView-v$Version-windows-x64"
$ZipPath = Join-Path $OutFullDir "SwiftView-v$Version-windows-x64.zip"

if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path $OutFullDir, (Join-Path $StageDir "fonts") | Out-Null

Copy-Item -Force $ExePath (Join-Path $StageDir "swiftview.exe")
Copy-Item -Force (Join-Path $RepoRoot "README.md") (Join-Path $StageDir "README.md")
foreach ($fontFile in $RequiredFonts) {
    Copy-Item -Force (Join-Path $ReleaseFontsDir $fontFile) (Join-Path $StageDir "fonts\$fontFile")
}
Copy-Item -Force (Join-Path $ReleaseFontsDir "OFL-Sarasa-Gothic.txt") (Join-Path $StageDir "fonts\OFL-Sarasa-Gothic.txt")

if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal

$zipItem = Get-Item $ZipPath
$zipHash = (Get-FileHash -Algorithm SHA256 -Path $ZipPath).Hash.ToLowerInvariant()
$exeHash = (Get-FileHash -Algorithm SHA256 -Path $ExePath).Hash.ToLowerInvariant()
$SumsPath = Join-Path $OutFullDir "SHA256SUMS.txt"
$sumsContent = "$zipHash  SwiftView-v$Version-windows-x64.zip`n$exeHash  swiftview.exe`n"
[System.IO.File]::WriteAllText($SumsPath, $sumsContent, (New-Object System.Text.UTF8Encoding($false)))

Write-Host ""
Write-Host "Portable Release Ready:"
Write-Host "  ZIP   : $($zipItem.FullName)"
Write-Host "  Size  : $([math]::Round($zipItem.Length / 1MB, 2)) MB ($($zipItem.Length) bytes)"
Write-Host "  SHA256: $zipHash"
Write-Host "  SUMS  : $SumsPath"
