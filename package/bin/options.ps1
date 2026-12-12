# options.ini of the package's folder: its keys, the values each takes, and reading and writing it.
# Dot-sourced by launch.ps1, which starts the game with them, and by configure.ps1, which asks for
# the game's folder, the output size and the add-ons.
#
# The launcher (Delusion.exe) writes game_dir, resolution, frame_rate, hdr, ray_tracing and soft_rt here too, so both ways
# of starting agree.
#
# The file is `key = value` lines; `;` or `#` starts a comment. A key left out has the value here.
# It is read and written as UTF-8, so a folder's name keeps its characters.
# `warm` is read for DelusionFix's options.ini files and has no effect in this build.
$OptionDefaults = [ordered]@{ game_dir = ''; frame_rate = 'default'; resolution = 'default'; stream_budget = 'auto'; licenses = 'none'; hdr = 'off'; mfg_unlocker = 'off'; weather_fix = 'on'; ray_tracing = 'on'; soft_rt = 'on'; prepare = 'auto'; warm = 'all'; hide_pipeline_banner = 'off'; kept_texture_cache_mb = 'default'; frame_log = 'on'; ray_reconstruction = 'off'; frame_generation_backend = 'game'; alias_sharing = 'auto'; warm_pipeline_index = 'on'; small_texture_heaps = 'off'; card_guard = 'on'; frame_warp = 'off'; game_language = 'auto'; lpt_dynamic_pop = 'off'; rt_phase_boost = 'off'; gantt_frame = 'off' }
# The output sizes the game has a display mode for: what the program's LARP_RESOLUTION takes.
$Resolutions = '3840x2160', '2560x1440', '1920x1080', '1664x936', '1280x720'
# The sizes options.ini may name (the launcher offers ultrawide and 16:10 ones too); one not in
# $Resolutions runs at the largest of those that fits in it (Resolve-Resolution).
$Outputs = '3840x2160', '3440x1440', '2560x1600', '2560x1440', '1920x1080', '1664x936', '1280x720'
# The add-ons by name: the store id the game asks about, and what it is.
$Addons = [ordered]@{
    ultimate = @{ id = '9PN4LLBR8RCH'; what = 'the Ultimate Edition Upgrade' }
    vcp      = @{ id = '9PLVSSH8849X'; what = 'the Vice City Pack' }
}

# The names of the add-ons a `licenses` value says are owned: none, all, or names separated by commas.
function Get-OwnedAddons([string]$Value, [string]$Ini) {
    $names = @(switch ($Value) {
            'none' { }
            'all' { $Addons.Keys }
            default { $_ -split ',' | ForEach-Object { $_.Trim() } }
        })
    foreach ($n in $names) {
        if (-not $Addons.Contains($n)) {
            throw "${Ini}: licenses is none, all, or names of $($Addons.Keys -join ', ') separated by commas, not $Value"
        }
    }
    @($names | Select-Object -Unique)
}

# Normalizes frame_rate into a value larp.exe understands ('uncapped'/'unlimited'/'0' -> '1000', or 1..1000).
function Resolve-FrameRate([string]$Value) {
    $v = $Value.Trim().ToLowerInvariant()
    if ($v -in '0', 'uncapped', 'unlimited') { return '1000' }
    $fps = 0
    if ([int]::TryParse($v, [ref]$fps) -and $fps -ge 1 -and $fps -le 1000) {
        return "$fps"
    }
    return $null
}

# The game's own size for a `resolution` value: itself where the game has it, else the largest of
# its sizes no wider and no taller ('default' stays 'default').
function Resolve-Resolution([string]$Value) {
    if ($Value -eq 'default' -or $Value -in $Resolutions) { return $Value }
    $w, $h = $Value -split 'x' | ForEach-Object { [int]$_ }
    foreach ($r in $Resolutions) {
        $rw, $rh = $r -split 'x' | ForEach-Object { [int]$_ }
        if ($rw -le $w -and $rh -le $h) { return $r }
    }
    '1280x720'
}

# The options of $Ini as a table by key, every value checked but the game's folder, which may not
# be set yet: launch.ps1 and configure.ps1 look for the game in it.
function Read-Options([string]$Ini) {
    $opt = @{}
    foreach ($k in $OptionDefaults.Keys) { $opt[$k] = $OptionDefaults[$k] }
    if (Test-Path -LiteralPath $Ini) {
        foreach ($line in Get-Content -LiteralPath $Ini -Encoding UTF8) {
            $t = $line.Trim()
            if (-not $t -or $t -match '^[;#]') { continue }
            $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim() }
            $k = $k.ToLowerInvariant()
            if ($null -eq $v -or -not $opt.ContainsKey($k)) { throw "${Ini}: not an option: $line" }
            # The folder's name is the rest of its line as written (it may hold a ; or a #); any
            # other value ends where a comment starts.
            if ($k -eq 'game_dir') { $v = $v.Trim('"') } else { $v = ($v -replace '[;#].*$', '').Trim().ToLowerInvariant() }
            $opt[$k] = $v
        }
    }
    if ($opt['frame_rate'] -ne 'default' -and -not (Resolve-FrameRate $opt['frame_rate'])) {
        throw "${Ini}: frame_rate must be default, 1..1000 or uncapped, not $($opt['frame_rate'])"
    }
    if ($opt['game_language'] -notin 'auto','en-us','pt-br','es-es','fr-fr','de-de','pl-pl','ru-ru','it-it','zh-cn') {
        throw "${Ini}: unsupported game_language $($opt['game_language'])"
    }
    if ($opt['weather_fix'] -notin 'on', 'off') {
        throw "${Ini}: weather_fix is on or off, not $($opt['weather_fix'])"
    }
    if ($opt['mfg_unlocker'] -notin 'on', 'off') {
        throw "${Ini}: mfg_unlocker is on or off, not $($opt['mfg_unlocker'])"
    }
    if ($opt['resolution'] -ne 'default' -and $opt['resolution'] -notin $Outputs) {
        throw "${Ini}: resolution is default or one of $($Outputs -join ', '), not $($opt['resolution'])"
    }
    if ($opt['ray_tracing'] -notin 'on', 'off') {
        throw "${Ini}: ray_tracing is on or off, not $($opt['ray_tracing'])"
    }
    if ($opt['soft_rt'] -notin 'on', 'off') {
        throw "${Ini}: soft_rt is on or off, not $($opt['soft_rt'])"
    }
    foreach ($key in 'hide_pipeline_banner', 'ray_reconstruction', 'small_texture_heaps', 'card_guard', 'frame_log', 'frame_warp', 'lpt_dynamic_pop', 'rt_phase_boost') {
        if ($opt[$key] -notin 'on', 'off') { throw "${Ini}: $key is on or off" }
    }
    $ganttFrame = [uint64]0
    if ($opt['gantt_frame'] -ne 'off' -and
        ($opt['gantt_frame'] -notmatch '^[0-9]+$' -or -not [uint64]::TryParse($opt['gantt_frame'], [ref]$ganttFrame))) {
        throw "${Ini}: gantt_frame must be off or a whole frame number"
    }
    if ($opt['gantt_frame'] -ne 'off') { $opt['gantt_frame'] = $ganttFrame.ToString([Globalization.CultureInfo]::InvariantCulture) }
    if ($opt['frame_generation_backend'] -notin 'game', 'off', 'xess') { throw "${Ini}: frame_generation_backend is game, off or xess" }
    if ($opt['alias_sharing'] -notin 'auto', 'off', 'on') { throw "${Ini}: alias_sharing is auto, off or on" }
    if ($opt['warm_pipeline_index'] -notin 'off', 'on', 'verify') { throw "${Ini}: warm_pipeline_index is off, on or verify" }
    $kept = 0
    if ($opt['kept_texture_cache_mb'] -ne 'default' -and
        (-not [int]::TryParse($opt['kept_texture_cache_mb'], [ref]$kept) -or $kept -lt 0 -or $kept -gt 2048)) {
        throw "${Ini}: kept_texture_cache_mb is default or 0..2048"
    }
    if ($opt['prepare'] -notin 'auto', 'off') {
        throw "${Ini}: prepare is auto or off, not $($opt['prepare'])"
    }
    if ($opt['hdr'] -notin 'on', 'off') {
        throw "${Ini}: hdr is on or off, not $($opt['hdr'])"
    }
    if ($opt['stream_budget'] -notmatch '^(default|auto|title|[1-9][0-9]{0,6})$') {
        throw "${Ini}: stream_budget is auto, title or a number of MB (as 4500), not $($opt['stream_budget'])"
    }
    if ($opt['warm'] -notin 'all', 'used', 'off') {
        throw "${Ini}: warm must be all, used, or off, not $($opt['warm'])"
    }
    $null = Get-OwnedAddons $opt['licenses'] $Ini
    $opt
}

# Writes `key = value` into $Ini in place of the key's line, every other line and comment kept; a key
# the file does not have goes at its end.
function Set-Option([string]$Ini, [string]$Key, [string]$Value) {
    $lines = @(if (Test-Path -LiteralPath $Ini) { Get-Content -LiteralPath $Ini -Encoding UTF8 })
    $at = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match "^\s*$([regex]::Escape($Key))\s*=") { $at = $i }
    }
    if ($at -ge 0) { $lines[$at] = "$Key = $Value" } else { $lines += "$Key = $Value" }
    $lines | Set-Content -LiteralPath $Ini -Encoding UTF8
}
