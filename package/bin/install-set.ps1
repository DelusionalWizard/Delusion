# Downloads one library set into bin\ without asking: the launcher's Setup screen runs it for the
# set the player pressed (Delusion.exe, `tasks::install`). The sets, their sources and pinned
# SHA-256s are libraries.ps1's. Exit 0 installed (or already there); otherwise the error's text
# is the last line written, which the launcher shows.
#
#   install-set.ps1 -Name D3D12 | . | dlss | streamline | fsr | xess | directstorage
param([Parameter(Mandatory)][string]$Name)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
if ($Name -eq 'directstorage') {
    try {
        & (Join-Path $bin 'install-directstorage.ps1')
        exit 0
    } catch {
        [Console]::Error.WriteLine($_.Exception.Message)
        exit 1
    }
}
. (Join-Path $bin 'libraries.ps1')
$set = @(Get-RuntimeLibrarySets) + @(Get-LibrarySets) | Where-Object { $_.name -eq $Name } | Select-Object -First 1
if (-not $set) { [Console]::Error.WriteLine("no library set named $Name"); exit 2 }
try {
    Install-Set $bin $set
    Write-Host "$($set.what): in $(Join-Path $bin $set.name)"
    exit 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
