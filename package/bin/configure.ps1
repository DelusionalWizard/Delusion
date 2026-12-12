# Sets the package up, and changes its setup when run again. Started by configure.cmd. In turn:
#
# 1. The game's folder (the one holding game_scarlett_master.exe). Asked for only while options.ini
#    names no folder with the game in it.
# 2. The output size and the add-ons owned. Enter keeps what options.ini has.
#    All three are written into options.ini in the package's folder, on its `game_dir`,
#    `resolution` and `licenses` lines (options.ps1).
# 3. The Agility SDK, SDL3 and optional DLSS, Streamline and FSR libraries:
#    each missing set is offered for download (libraries.ps1).
# 4. NVIDIA's shader heap setting in the driver's profile for bin\larp.exe, as administrator after
#    a yes where it is not there yet.
#
#   configure.cmd
#   configure.cmd -GameDir D:\GTA6     names the folder, also where one is already named
param([string]$GameDir)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin
. (Join-Path $bin 'options.ps1')
. (Join-Path $bin 'libraries.ps1')
$larp = Join-Path $bin 'larp.exe'
if (-not (Test-Path -LiteralPath $larp -PathType Leaf)) {
    throw "No larp.exe at $larp. Extract the complete release ZIP again."
}

# One of $Items (each a value and what it is) by its number; Enter keeps $Now.
function Read-Choice([string]$Title, [object[]]$Items, [string]$Now) {
    Write-Host ''
    Write-Host "$Title (now: $Now)"
    for ($i = 0; $i -lt $Items.Count; $i++) {
        Write-Host ('  {0}  {1,-11}{2}' -f ($i + 1), $Items[$i].value, $Items[$i].what)
    }
    while ($true) {
        $answer = Read-Host "Number, or Enter to keep $Now"
        $answer = "$answer".Trim()
        if (-not $answer) { return $Now }
        $n = 0
        if ([int]::TryParse($answer, [ref]$n) -and $n -ge 1 -and $n -le $Items.Count) { return $Items[$n - 1].value }
        Write-Host "  not a number from 1 to $($Items.Count)"
    }
}

$ini = Join-Path $here 'options.ini'
$opt = Read-Options $ini

# 1. The game's folder.
$exe = 'game_scarlett_master.exe'
$known = ''
if (-not $GameDir) { $known = $opt['game_dir'] }
if ($known -and -not (Test-Path -LiteralPath (Join-Path $known $exe))) {
    Write-Host "options.ini names $known as the game's folder, which has no $exe"
    $known = ''
}
if ($known) {
    Write-Host "game folder: $known (configure.cmd -GameDir <folder> names another)"
} else {
    if (-not $GameDir) { $GameDir = Read-Host "Folder of the game (the one with $exe)" }
    $GameDir = $GameDir.Trim().Trim('"')
    if (-not $GameDir -or -not (Test-Path -LiteralPath (Join-Path $GameDir $exe))) {
        throw "no $exe in $GameDir"
    }
    $GameDir = (Resolve-Path -LiteralPath $GameDir).Path
    Set-Option $ini 'game_dir' $GameDir
    Write-Host "game folder: $GameDir"
}

# 2. The output size and the add-ons.
$sizes = @(@{ value = 'default'; what = "the size the game's own settings hold" })
$sizes += $Resolutions | ForEach-Object { @{ value = $_; what = '' } }
$resolution = Read-Choice 'Output size the game renders at' $sizes $opt['resolution']
if ($resolution -ne $opt['resolution']) { Set-Option $ini 'resolution' $resolution }

$owned = @(
    @{ value = 'all'; what = 'every one below' }
    @{ value = 'none'; what = '' }
)
$owned += $Addons.Keys | ForEach-Object { @{ value = $_; what = $Addons[$_].what } }
$licenses = Read-Choice 'Add-ons you own on your own Xbox account' $owned $opt['licenses']
if ($licenses -ne $opt['licenses']) { Set-Option $ini 'licenses' $licenses }
Write-Host ''
Write-Host "options.ini: resolution = $resolution, licenses = $licenses"

# 3. The libraries the package does not carry.
Install-Libraries $bin (Get-RuntimeLibrarySets)
Install-Libraries $bin (Get-LibrarySets)

# 4. NVIDIA's shader heap setting in the driver's profile for bin\larp.exe (`larp nvprofile`: exit
#    code 0 set, 1 failed, 2 needs administrator rights, 3 nothing to do here). The driver's
#    settings are written only by an administrator, so where that is needed it runs again as one,
#    after a yes, with Windows' own prompt.
Write-Host ''
& $larp nvprofile *> $null
switch ($LASTEXITCODE) {
    0 { Write-Host "NVIDIA shader heap: set in the driver's profile." }
    3 { Write-Host 'NVIDIA shader heap: nothing to do on this PC.' }
    2 {
        $answer = Read-Host "Set NVIDIA's shader heap in the driver's profile now? Windows asks for administrator rights for this one step [Y/n]"
        if ($answer -match '^\s*n') {
            Write-Host 'not set; configure.cmd asks again'
        } else {
            try {
                $p = Start-Process -FilePath $larp -ArgumentList 'nvprofile' -Verb RunAs -Wait -PassThru -WindowStyle Hidden
                if ($p.ExitCode -in 0, 3) { Write-Host "NVIDIA shader heap: set in the driver's profile." }
                else { Write-Warning "larp nvprofile as administrator: exit code $($p.ExitCode)" }
            } catch {
                Write-Warning "not set: $($_.Exception.Message). configure.cmd asks again."
            }
        }
    }
    default { Write-Warning "NVIDIA shader heap check failed (exit $LASTEXITCODE); see the log." }
}

Write-Host ''
Write-Host 'now start series-x.cmd or series-s.cmd'
