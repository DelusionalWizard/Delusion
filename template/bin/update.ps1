# bin\update.ps1
param(
    [switch]$Prompt   # force the variant prompt even if a variant is saved
)

$ErrorActionPreference = "Stop"
$Repo       = "DelusionalWizard/DelusionFix"
$GameRoot   = Split-Path -Parent $PSScriptRoot          # bin\ -> game root
$VersionFile = Join-Path $GameRoot "DelusionVersion.txt"

# Files we never overwrite from the zip
$ExcludeNames = @("series-s.cmd", "series-x.cmd", "options.ini", "DelusionVersion.txt")

# Variant definitions: key -> (display name, asset name)
$Variants = @{
    "full" = @{ Label = "DelusionFix.zip (10GB+ GFX cards)";  Asset = "DelusionFix.zip" }
    "8gb"  = @{ Label = "DelusionFix8GB.zip (8GB GFX cards)"; Asset = "DelusionFix8GB.zip" }
}

# ------------------------------------------------------------------
# 1. Read local version + variant
# ------------------------------------------------------------------
$FirstRun     = -not (Test-Path $VersionFile)
$LocalVersion = "0.0.0"
$LocalVariant = $null

if ($FirstRun) {
    Write-Host "DelusionVersion.txt not found - treating as first run."
} else {
    $raw = (Get-Content $VersionFile -Raw).Trim()

    # Tolerate both "1.7.2`n8gb" and legacy "1.7.28gb" (suffix match on known variants)
    foreach ($v in $Variants.Keys) {
        if ($raw -match "(?i)$([regex]::Escape($v))$") {
            $LocalVariant = $v
            $raw = $raw.Substring(0, $raw.Length - $v.Length).Trim()
            break
        }
    }
    $LocalVersion = ($raw -split '\s+')[0]
    Write-Host "Local version: $LocalVersion (variant: $(if ($LocalVariant) { $LocalVariant } else { 'unknown' }))"
}

# ------------------------------------------------------------------
# 2. Latest release from GitHub
# ------------------------------------------------------------------
Write-Host "Checking GitHub for latest release..."
try {
    $LatestRelease = Invoke-RestMethod `
        -Uri "https://api.github.com/repos/$Repo/releases/latest" `
        -Headers @{ "User-Agent" = "PowerShell-Update-Script" }
    $LatestVersion = $LatestRelease.tag_name -replace '^v', ''
} catch {
    Write-Warning "Could not check for updates: $_"
    if ($FirstRun) {
        Write-Error "First run requires an internet connection to download the game files."
        exit 1
    }
    exit 0   # already installed, just let the game launch
}
Write-Host "Latest version on GitHub: $LatestVersion"

# ------------------------------------------------------------------
# 3. Version check FIRST - nothing to do? Exit before any prompting.
# ------------------------------------------------------------------
$VersionIsNewer = [version]$LatestVersion -gt [version]$LocalVersion
if (-not $VersionIsNewer) {
    Write-Host "Already up to date ($LocalVersion)."
    # Keep the variant line in sync if we have one; don't prompt.
    if ($LocalVariant) {
        Set-Content -Path $VersionFile -Value "$LocalVersion`n$LocalVariant" -NoNewline
    }
    exit 0
}

# ------------------------------------------------------------------
# 4. A newer version exists - now decide the variant
# ------------------------------------------------------------------
$NeedPrompt = $FirstRun -or $Prompt -or (-not $LocalVariant) -or (-not $Variants.ContainsKey($LocalVariant))

if ($NeedPrompt) {
    Write-Host ""
    Write-Host "Select which DelusionFix to install/update to:"
    Write-Host "  1) $($Variants['full'].Label)"
    Write-Host "  2) $($Variants['8gb'].Label)"
    do {
        $choice = Read-Host "Enter 1 or 2"
    } until ($choice -in @("1","2"))
    $LocalVariant = switch ($choice) { "1" { "full" } "2" { "8gb" } }
    Write-Host "Selected variant: $LocalVariant"
}

# ------------------------------------------------------------------
# 5. Locate the asset for the chosen variant (re-prompt on miss)
# ------------------------------------------------------------------
$AssetName = $Variants[$LocalVariant].Asset
$Asset = $LatestRelease.assets | Where-Object { $_.name -eq $AssetName }

if (-not $Asset -and -not $NeedPrompt) {
    Write-Warning "Asset '$AssetName' not found in release $LatestVersion. Asking again..."
    Write-Host ""
    Write-Host "Select which DelusionFix to install/update to:"
    Write-Host "  1) $($Variants['full'].Label)"
    Write-Host "  2) $($Variants['8gb'].Label)"
    do { $choice = Read-Host "Enter 1 or 2" } until ($choice -in @("1","2"))
    $LocalVariant = switch ($choice) { "1" { "full" } "2" { "8gb" } }
    $AssetName = $Variants[$LocalVariant].Asset
    $Asset = $LatestRelease.assets | Where-Object { $_.name -eq $AssetName }
}

if (-not $Asset) {
    Write-Error "Asset '$AssetName' not found in release $LatestVersion. Aborting."
    exit 1
}

# ------------------------------------------------------------------
# 6. Download, stage, filter, copy
# ------------------------------------------------------------------
Write-Host "Updating from $LocalVersion to $LatestVersion ($LocalVariant)..."

$ZipPath = Join-Path $env:TEMP $AssetName
Write-Host "Downloading $AssetName..."
Invoke-WebRequest -Uri $Asset.browser_download_url -OutFile $ZipPath

$Staging = Join-Path $env:TEMP "DelusionFix_Staging"
if (Test-Path $Staging) { Remove-Item -Path $Staging -Recurse -Force }

Write-Host "Extracting to staging folder..."
Expand-Archive -Path $ZipPath -DestinationPath $Staging -Force

Write-Host "Copying files to $GameRoot (skipping $($ExcludeNames -join ', '))..."
Get-ChildItem -Path $Staging -Recurse -File | ForEach-Object {
    $rel = $_.FullName.Substring($Staging.Length).TrimStart('\')
    if ($ExcludeNames -contains $_.Name) {
        Write-Host "  skipping $rel"
        return
    }
    $dest = Join-Path $GameRoot $rel
    $destDir = Split-Path -Parent $dest
    if (-not (Test-Path $destDir)) { New-Item -ItemType Directory -Path $destDir -Force | Out-Null }
    Copy-Item -Path $_.FullName -Destination $dest -Force
}

Remove-Item -Path $Staging -Recurse -Force
Remove-Item -Path $ZipPath -Force

# ------------------------------------------------------------------
# 7. Record version + variant
# ------------------------------------------------------------------
Set-Content -Path $VersionFile -Value "$LatestVersion`n$LocalVariant" -NoNewline
Write-Host "Version file updated to $LatestVersion ($LocalVariant)."