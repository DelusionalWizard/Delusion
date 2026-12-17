# Optional x64 runtime for the native storage preview.
# Pass -PackagePath <Microsoft.Direct3D.DirectStorage.1.3.0.nupkg> for offline setup.
[CmdletBinding()]
param([string]$PackagePath)

$ErrorActionPreference = 'Stop'
$destination = Join-Path $PSScriptRoot 'directstorage'
$uri = 'https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.directstorage/1.3.0/microsoft.direct3d.directstorage.1.3.0.nupkg'
$packageHash = '8AB6C1082537565388B79050D94FDD7F5F437CD0F1D909E7B19F786042B97177'
$files = [ordered]@{
    'dstorage.dll'     = 'CAE65787F61514BEC6F012F44546E68B19E39D8854A9AB52AF813370D44B272A'
    'dstoragecore.dll' = 'CF85B19A92A8276F8BACA0DB9BBCD60735BAD50768DEB303D310E84D5F4FDD11'
    'LICENSE.txt'      = 'BB689ACFF3C600D66216DAB91DFCEC34016CB0B7DFFD7A19BD8B761DF7932803'
    'NOTICES.txt'      = 'D62350CA1D4735CDF09D9CD21151EFFB4F9B9FD089FC09B97180662D3D7774F1'
}

function Assert-StorageDigest([IO.Stream]$Stream, [string]$Expected, [string]$Name) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $actual = [BitConverter]::ToString($sha.ComputeHash($Stream)).Replace('-', '')
        if ($actual -ne $Expected) { throw "SHA-256 mismatch for $Name." }
    } finally {
        $sha.Dispose()
    }
}

# The signature check is a second opinion: the SHA-256 pins above already name Microsoft's exact
# files. Windows PowerShell can fail to load its own Security module (a PowerShell 7 module path
# inherited from the parent, or a damaged module), so load it from this PowerShell's own folder and,
# when that still fails, rely on the pins rather than refuse the install.
$script:signatureCheck = $true
try {
    Import-Module (Join-Path $PSHOME 'Modules\Microsoft.PowerShell.Security') -ErrorAction Stop
    $null = Get-Command Get-AuthenticodeSignature -ErrorAction Stop
} catch {
    $script:signatureCheck = $false
    Write-Host "Signature check unavailable ($($_.Exception.Message.Split([char]10)[0].Trim())); the files are verified by their SHA-256 pins."
}

function Assert-StorageRuntime([string]$Folder) {
    $dir = Get-Item -LiteralPath $Folder -Force
    if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected a regular DirectStorage directory at $Folder."
    }
    foreach ($name in $files.Keys) {
        $path = Join-Path $Folder $name
        $item = Get-Item -LiteralPath $path -Force
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Expected a regular file at $path."
        }
        $stream = [IO.File]::OpenRead($path)
        try {
            Assert-StorageDigest $stream $files[$name] $path
            if ($script:signatureCheck -and $name.EndsWith('.dll')) {
                $signature = Get-AuthenticodeSignature -LiteralPath $path
                if ($signature.Status -ne 'Valid' -or
                    $signature.SignerCertificate.Subject -notmatch '(^|,\s*)O=Microsoft Corporation(,|$)') {
                    throw "Expected a valid Microsoft signature on $path."
                }
            }
        } finally {
            $stream.Dispose()
        }
    }
}

if (Test-Path -LiteralPath $destination) {
    Assert-StorageRuntime $destination
    Write-Host 'DirectStorage 1.3.0 x64 is already installed and verified.'
    return
}

# Use a sibling directory for a single, same-volume publication. Keep
# the package outside that directory so only the four pinned entries ship.
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$stage = Join-Path $PSScriptRoot ('.directstorage-' + [guid]::NewGuid().ToString('N'))
$download = "$stage.nupkg"
$downloaded = $false
New-Item -Path $stage -ItemType Directory | Out-Null
try {
    if ($PackagePath) {
        $source = (Get-Item -LiteralPath $PackagePath -Force).FullName
    } else {
        Write-Host 'Downloading Microsoft DirectStorage 1.3.0 x64 from NuGet...'
        Add-Type -AssemblyName System.Net.Http
        $handler = [Net.Http.HttpClientHandler]::new()
        if ($handler.PSObject.Properties['SslProtocols']) {
            $handler.SslProtocols = [Security.Authentication.SslProtocols]::Tls12
        }
        $client = [Net.Http.HttpClient]::new($handler)
        try {
            $output = [IO.File]::Open($download, [IO.FileMode]::CreateNew)
            $downloaded = $true
            try {
                $inputStream = $client.GetStreamAsync($uri).GetAwaiter().GetResult()
                try { $inputStream.CopyTo($output) } finally { $inputStream.Dispose() }
            } finally {
                $output.Dispose()
            }
        } finally {
            $client.Dispose()
        }
        $source = $download
    }

    # Hash and extract from the same read-only handle.
    $stream = [IO.File]::OpenRead($source)
    try {
        Assert-StorageDigest $stream $packageHash $source
        $stream.Position = 0
        $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
        try {
            foreach ($name in $files.Keys) {
                $member = if ($name.EndsWith('.dll')) { "native/bin/x64/$name" } else { $name }
                $entry = $zip.GetEntry($member)
                if (!$entry) { throw "Missing $member in the DirectStorage package." }
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $stage $name), $false)
            }
        } finally {
            $zip.Dispose()
        }
    } finally {
        $stream.Dispose()
    }
    Assert-StorageRuntime $stage
    try {
        [IO.Directory]::Move($stage, $destination)
    } catch [IO.IOException] {
        # If another installer won the rename, verify its complete set.
        if (!(Test-Path -LiteralPath $destination)) { throw }
        Assert-StorageRuntime $destination
    }
    Write-Host "Verified Microsoft DirectStorage 1.3.0 x64 in $destination."
} finally {
    if ($downloaded) { [IO.File]::Delete($download) }
    if ([IO.Directory]::Exists($stage)) {
        # Never recursively delete a user directory, even on an error.
        foreach ($name in $files.Keys) {
            [IO.File]::Delete((Join-Path $stage $name))
        }
        [IO.Directory]::Delete($stage, $false)
    }
}
