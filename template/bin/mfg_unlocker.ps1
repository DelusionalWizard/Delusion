# Auto-detects the NVIDIA GPU generation (RTX 40 / RTX 30 / RTX 20 / RTX 50)
# and downloads the corresponding high-multiplier Frame Generation unlocker
# package with pinned SHA-256 verification.
#
# Usage:
#   mfg_unlocker.ps1 [-Series auto|rtx40|rtx30|rtx20|rtx50] [-BinDir <path>] [-Force] [-Quiet]
#
# Exit codes:
#   0  Success (downloaded or already installed)
#   1  Download, verification, or extraction failed
#   2  Unsupported or non-NVIDIA GPU detected
param(
    [ValidateSet('auto', 'rtx40', 'rtx30', 'rtx20', 'rtx50')]
    [string]$Series = 'auto',
    [string]$BinDir = $PSScriptRoot,
    [switch]$Force,
    [switch]$Quiet
)

$ErrorActionPreference = 'Stop'

function Write-Info([string]$Message) {
    if (-not $Quiet) { Write-Host $Message }
}

function Get-FileSha256Hex([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($Path)
        try {
            [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
        } finally {
            $stream.Dispose()
        }
    } finally {
        $sha.Dispose()
    }
}

function Detect-NvidiaGpu {
    $adapters = @()
    try {
        $adapters = @(Get-CimInstance -ClassName Win32_VideoController -ErrorAction Stop)
    } catch {
        try {
            $adapters = @(Get-WmiObject -Class Win32_VideoController -ErrorAction Stop)
        } catch {
            $adapters = @()
        }
    }

    $nv = $null
    foreach ($a in $adapters) {
        $name = [string]$a.Name
        $pnp = [string]$a.PNPDeviceID
        if ($name -match 'NVIDIA|GeForce|RTX|Quadro|TITAN' -or $pnp -match 'VEN_10DE') {
            $nv = $a
            if ($name -match 'RTX') { break }
        }
    }
    if (-not $nv) {
        $first = if ($adapters.Count -gt 0) { [string]$adapters[0].Name } else { 'Unknown GPU' }
        return @{ series = 'none'; name = $first }
    }

    $gpuName = [string]$nv.Name
    $pnp = [string]$nv.PNPDeviceID
    $detected = 'other'

    if ($gpuName -match '(?i)\bAda\b') {
        $detected = 'rtx40'
    } elseif ($gpuName -match '(?i)RTX\s*50\d{2}') {
        $detected = 'rtx50'
    } elseif ($gpuName -match '(?i)RTX\s*40\d{2}') {
        $detected = 'rtx40'
    } elseif ($gpuName -match '(?i)RTX\s*(30\d{2}|A\d{4})') {
        $detected = 'rtx30'
    } elseif ($gpuName -match '(?i)(RTX\s*20\d{2}|TITAN\s+RTX|Quadro\s+RTX)') {
        $detected = 'rtx20'
    } elseif ($pnp -match 'DEV_([0-9A-Fa-f]{4})') {
        $devId = [Convert]::ToInt32($Matches[1], 16)
        if ($devId -ge 0x2B00 -and $devId -le 0x2FFF) { $detected = 'rtx50' }
        elseif ($devId -ge 0x2600 -and $devId -le 0x28FF) { $detected = 'rtx40' }
        elseif ($devId -ge 0x2200 -and $devId -le 0x25FF) { $detected = 'rtx30' }
        elseif (($devId -ge 0x1E00 -and $devId -le 0x1FFF) -or ($devId -ge 0x2100 -and $devId -le 0x21FF)) { $detected = 'rtx20' }
    }

    return @{ series = $detected; name = $gpuName }
}

function Get-MfgPackageSpec([string]$TargetSeries) {
    switch ($TargetSeries) {
        'rtx40' {
            return @{
                series      = 'rtx40'
                package     = 'MFG-Unlocker v1.7.3'
                from        = 'github.com/dashdogy/MFG-Unlocker'
                size        = 'about 5 MB'
                archive     = 'https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip'
                sha256      = '004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222'
                mode        = 'single_dll'
                archive_dll = 'MFGUnlocker.dll'
                target_dll  = 'winmm.dll'
            }
        }
        'rtx50' {
            return @{
                series      = 'rtx50'
                package     = 'MFG-Unlocker v1.7.3'
                from        = 'github.com/dashdogy/MFG-Unlocker'
                size        = 'about 5 MB'
                archive     = 'https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip'
                sha256      = '004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222'
                mode        = 'single_dll'
                archive_dll = 'MFGUnlocker.dll'
                target_dll  = 'winmm.dll'
            }
        }
        'rtx30' {
            return @{
                series     = 'rtx30'
                package    = 'dlssg_for_sm86 v0.4.3-bugfix2'
                from       = 'github.com/sdli1995/dlssg_for_sm86'
                size       = 'about 139 MB'
                archive    = 'https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip'
                sha256     = '032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860'
                mode       = 'full_extract'
                target_dll = 'version.dll'
            }
        }
        'rtx20' {
            return @{
                series     = 'rtx20'
                package    = 'dlssg_for_sm86 v0.4.3-bugfix2'
                from       = 'github.com/sdli1995/dlssg_for_sm86'
                size       = 'about 139 MB'
                archive    = 'https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip'
                sha256     = '032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860'
                mode       = 'full_extract'
                target_dll = 'version.dll'
            }
        }
        default { return $null }
    }
}

$gpuInfo = Detect-NvidiaGpu
$resolvedSeries = if ($Series -eq 'auto') { $gpuInfo.series } else { $Series }
$spec = Get-MfgPackageSpec $resolvedSeries

if (-not $spec) {
    Write-Error "Unsupported GPU for MFG Unlocker: $($gpuInfo.name) (detected: $resolvedSeries). Supported: RTX 20 / RTX 30 / RTX 40 / RTX 50."
    exit 2
}

$mfgRoot = Join-Path $BinDir 'mfg'
$targetDir = Join-Path $mfgRoot $spec.series
$targetDll = Join-Path $targetDir $spec.target_dll
$activeFile = Join-Path $mfgRoot 'active.txt'

New-Item -ItemType Directory -Force $targetDir | Out-Null

if (-not $Force -and (Test-Path -LiteralPath $targetDll -PathType Leaf)) {
    Set-Content -LiteralPath $activeFile -Value "$($spec.series)|$($spec.target_dll)|$($spec.package)" -Encoding UTF8
    Write-Info "OK|ALREADY|$($spec.series)|$($spec.package)|$targetDll"
    exit 0
}

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $ProgressPreference = 'SilentlyContinue'
    Add-Type -AssemblyName System.IO.Compression.FileSystem

    $part = Join-Path $mfgRoot ("mfg-" + [guid]::NewGuid().ToString('N') + '.part')
    $zip = $null
    try {
        Write-Info "Downloading $($spec.package) ($($spec.size)) from $($spec.from) ..."
        Invoke-WebRequest -Uri $spec.archive -OutFile $part -UseBasicParsing

        $hash = Get-FileSha256Hex $part
        if ($hash -ne $spec.sha256.ToLowerInvariant()) {
            throw "SHA-256 mismatch for $($spec.package): expected $($spec.sha256), got $hash"
        }

        $zip = [IO.Compression.ZipFile]::OpenRead($part)
        if ($spec.mode -eq 'single_dll') {
            $entry = $zip.Entries | Where-Object { $_.Name -ieq $spec.archive_dll } | Select-Object -First 1
            if (-not $entry) {
                throw "Archive does not contain $($spec.archive_dll)"
            }
            $tmpDll = "$part.dll"
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $tmpDll, $true)
            Move-Item -LiteralPath $tmpDll -Destination $targetDll -Force
        } else {
            # Extract all files while stripping any single top-level folder prefix if present.
            $rootPrefix = ''
            $fileEntries = @($zip.Entries | Where-Object { -not [string]::IsNullOrEmpty($_.Name) })
            $firstParts = @($fileEntries | ForEach-Object { ($_.FullName -replace '\\', '/').Split('/')[0] } | Select-Object -Unique)
            if ($firstParts.Count -eq 1 -and -not ($fileEntries | Where-Object { ($_.FullName -replace '\\', '/') -eq $firstParts[0] })) {
                $rootPrefix = "$($firstParts[0])/"
            }
            foreach ($entry in $fileEntries) {
                $rel = ($entry.FullName -replace '\\', '/')
                if ($rootPrefix -and $rel.StartsWith($rootPrefix)) {
                    $rel = $rel.Substring($rootPrefix.Length)
                }
                if ([string]::IsNullOrWhiteSpace($rel)) { continue }
                $dest = Join-Path $targetDir ($rel -replace '/', '\')
                $destParent = Split-Path -Parent $dest
                if ($destParent) { New-Item -ItemType Directory -Force $destParent | Out-Null }
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dest, $true)
            }
            if (-not (Test-Path -LiteralPath $targetDll -PathType Leaf)) {
                throw "Extracted archive does not contain $($spec.target_dll)"
            }
        }
    } finally {
        if ($zip) { $zip.Dispose() }
        Remove-Item -LiteralPath $part, "$part.dll" -ErrorAction SilentlyContinue
    }

    Set-Content -LiteralPath $activeFile -Value "$($spec.series)|$($spec.target_dll)|$($spec.package)" -Encoding UTF8
    Write-Info "OK|DOWNLOADED|$($spec.series)|$($spec.package)|$targetDll"
    exit 0
} catch {
    Write-Error "Failed to install $($spec.package): $($_.Exception.Message)"
    exit 1
}
