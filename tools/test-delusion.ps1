# Run against a disposable installation. No game, settings dialog or network is opened.
param([Parameter(Mandatory)][string]$Package)
$ErrorActionPreference='Stop'
$Package=(Resolve-Path -LiteralPath $Package).Path
$bin=Join-Path $Package 'bin'
$here=Join-Path ([IO.Path]::GetTempPath()) ('delusion-smoke-'+[guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory("$here/bin")|Out-Null
[IO.Directory]::CreateDirectory("$here/title folder")|Out-Null
foreach($name in 'defaults.ps1','launch.ps1'){Copy-Item -LiteralPath "$bin/$name" -Destination "$here/bin"}
foreach($file in 'bin/larp.exe','title folder/game_scarlett_master.exe'){[IO.File]::Create("$here/$file").Dispose()}
$env:LARP_DATA_DIR="$here/data"
$env:LARP_CACHE_DIR="$here/cache-v06"
$env:LARP_LAUNCH_CONTROL=$null
$fake="$here/bin/launch.ps1"
function Read-LaunchPlan([string]$Overrides) {
    [IO.File]::WriteAllText("$here/options.ini","game_dir = $here/title folder`r`n"+$Overrides)
    $output=& powershell.exe -NoProfile -ExecutionPolicy Bypass -File $fake -Check -SeriesS
    if($LASTEXITCODE){throw 'Checking launch plan failed'}
    $output|ConvertFrom-Json
}
$base=Read-LaunchPlan ""
if($base.gpu -ne '0' -or $base.vram -ne '0' -or $base.cpu -ne 'control' -or $base.um -ne '0' -or $base.packed -ne '1' -or $base.profile -ne 'series-s' -or $base.shader_replace -ne 'off' -or $base.prepare -or $base.cache -ne "$here\cache-v06"){throw 'Bad default plan'}
$low=Read-LaunchPlan "hybrid_um=on`nlow_memory=on`ncpu_policy=workers`nresolution=1920x1080`nframe_generation_backend=off`nalias_sharing=off`npresent_queue=on"
if($low.um -ne '1' -or $low.cpu -ne 'workers' -or $low.prewarm -ne 'essential' -or $low.resolution -ne '1920x1080' -or $low.alias -ne '0' -or $low.present -ne '1' -or $low.frame_generation -ne 'off'){throw 'Bad low-memory plan'}
$off=Read-LaunchPlan "hybrid_um=on`ngpu_reuse=off`ncpu_policy=control`nlow_memory=off"
$video=Read-LaunchPlan "hybrid_um=off`nadaptive_vram=on`ncpu_policy=rtcache"
if($video.um -ne '0' -or $video.vram -ne '1' -or $video.cpu -ne 'rtcache'){throw 'VRAM or RT setting lost'}
if($off.um -ne '1' -or $off.gpu -ne '0' -or $off.cpu -ne 'control' -or $off.prewarm -ne 'full'){throw 'Control policy mismatch'}
[IO.Directory]::CreateDirectory("$here/cache-v06/pipelines")|Out-Null
[IO.File]::Create("$here/cache-v06/pipelines/created-pipelines.bin").Dispose()
if(!(Read-LaunchPlan 'prepare=auto').prepare -or (Read-LaunchPlan 'prepare=off').prepare){throw 'Preparation preference ignored'}
$ticket="$here/launch-ticket"
[IO.Directory]::CreateDirectory($ticket)|Out-Null
$env:LARP_LAUNCH_CONTROL=$ticket
[IO.File]::Create("$ticket/cancelled").Dispose()
& powershell.exe -NoProfile -ExecutionPolicy Bypass -File $fake -SeriesS -Check
if($LASTEXITCODE -ne 1223 -or (Test-Path "$ticket/started")){throw 'Cancel ticket ignored'}
$env:LARP_LAUNCH_CONTROL=$null
$settings="$here/data/7952987A/settings.ini"
$engine="$bin/larp.exe"
$set=& $engine settings set --file $settings upscaler=dlss upscaler_mode=quality frame_rate=30 frame_generation=off texture_detail=full
if($LASTEXITCODE -or @($set|Where-Object {$_ -match '\t(set|unchanged)$'}).Count -ne 5){throw "Settings save failed $set"}
$newer=& $engine settings set --file $settings --seen frame_rate=60 frame_rate=120
if($LASTEXITCODE -or "$newer" -notmatch 'newer\t30'){throw 'Overwrote a newer selection'}
$list=& $engine settings list --file $settings
if($LASTEXITCODE -or !($list -match '^frame_rate\t[^\t]+\t[^\t]+\t[^\t]+\t30\t')){throw 'Settings round-trip failed'}
if(Test-Path "$bin/shader-replace"){throw 'Unexpected external shader overrides'}
"PASS. Default, memory and control policies, preparation, cancellation and $($list.Count) settings. Isolated test files at $here"
exit 0
