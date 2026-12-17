# Delusion 2.0 Windows runner. This installation owns its cache and data.
param([switch]$SeriesS,[switch]$Check,[switch]$Intro)
$ErrorActionPreference='Stop'
$bin=$PSScriptRoot
$here=Split-Path -Parent $bin
$control=$env:LARP_LAUNCH_CONTROL
$exe=Join-Path $bin 'larp.exe'
function Read-DelusionOptions([string]$Path) {
    $result=@{}
    if(Test-Path -LiteralPath $Path -PathType Leaf) {
        foreach($line in [IO.File]::ReadAllLines($Path)){
            if($line -match '^\s*([A-Za-z0-9_]+)\s*=\s*(.*?)\s*$') {
                $key=$Matches[1];$value=$Matches[2]
                if ($key -ne 'game_dir') {$value=($value -replace '[;#].*$','').Trim().ToLowerInvariant()}
                $result[$key]=$value
            }
        }
    }
    return $result
}
function Test-LaunchCancelled {
    return $control -and (Test-Path -LiteralPath (Join-Path $control 'cancelled') -PathType Leaf)
}
if(Test-LaunchCancelled){exit 1223}
$opt=Read-DelusionOptions (Join-Path $here 'options.ini')
$profile=if($SeriesS){'series-s'}else{'series-x'}
if(!$opt.game_dir){throw 'Choose a game folder in Delusion first.'}
$title=Join-Path $opt.game_dir 'game_scarlett_master.exe'
if(!(Test-Path -LiteralPath $title -PathType Leaf)){throw "Game executable missing in $($opt.game_dir)"}
if(!(Test-Path -LiteralPath $exe -PathType Leaf)){throw 'Extract the complete Delusion package.'}
. (Join-Path $bin 'defaults.ps1')
$ram=0
try {$ram=[int64]((Get-CimInstance Win32_ComputerSystem -Property TotalPhysicalMemory).TotalPhysicalMemory / 1MB)}catch{}
Apply-MemoryRuntimeDefaults $runtimeDefaults $opt $ram
foreach($key in $runtimeDefaults.Keys){
    if($null -ne $runtimeDefaults[$key]){[Environment]::SetEnvironmentVariable($key,$runtimeDefaults[$key],'Process')}
}
$env:LARP_GAME_DIR=$opt.game_dir
$env:LARP_CACHE_DIR=Join-Path $here 'cache-v06'
$env:LARP_DATA_DIR=Join-Path $here 'data'
$env:LARP_SHADER_REPLACE='off'
$env:LARP_SHADER_TUNE_JSON=Join-Path $bin 'shader_tune_table.json'
$env:LARP_DLSS_PATH=Join-Path $bin 'dlss'
$env:LARP_FSR_PATH=Join-Path $bin 'fsr'
$env:LARP_XESS_PATH=Join-Path $bin 'xess'
$env:LARP_STREAMLINE_DIR=Join-Path $bin 'streamline'
$env:LARP_SDL_PATH=$bin
$env:LARP_SCREENSHOTS=Join-Path $here 'screenshots'
$env:LARP_CONTROLS_INI=Join-Path $here 'controls.ini'
$env:LARP_BINDINGS_INI=Join-Path $here 'bindings.ini'
$env:LARP_CONTROLLER_BINDINGS=Join-Path $here 'controller-bindings.ini'
$env:LARP_MODS_DIR=Join-Path $here 'mods'
$env:LARP_INPLACE='0'
$env:LARP_HEAP_AHEAD='0'
$env:LARP_RECOMP='0'
$env:LARP_ANISO_16='1'
$env:LARP_DLSS_REACTIVE='0'
$env:LARP_S3_FAST_CLEAR='1'
$env:LARP_FLM3='1'
$env:LARP_SHADER_D2='1'
$env:LARP_W32_PRESSURE_HOIST='1'
$env:LARP_REPLACE_SIG_GUARD='1'
$env:LARP_CS_S23_SINGLE_BANK='1'
$env:LARP_CS_SINGLE_ROOT='1'
$env:LARP_PROMO_FAST_USE_AT='1'
$env:LARP_DESC_READ_YIELD='1'
$env:LARP_TTAS_SPIN_CAP='1024'
$env:LARP_SWAPCHAIN_BUFFERS='3'
$env:LARP_SINGLE_READ_STAND='1'
$env:LARP_XMA_SIMD='1'
$env:LARP_HELD_LATELY_64='1'
$env:LARP_WORK_BALANCE='off'
$env:LARP_CPU_TRIAL=if($opt.cpu_policy -in 'workers','schedule','rtcache'){$opt.cpu_policy}else{'control'}
$env:LARP_DELUSION_GPU=if($opt.gpu_reuse -eq 'on'){'1'}else{'0'}
$env:LARP_DELUSION_UM=if($opt.hybrid_um -eq 'on'){'1'}else{'0'}
$env:LARP_DELUSION_VRAM=if($opt.adaptive_vram -eq 'on'){'1'}else{'0'}
if(!$Check -and !(Test-Path -LiteralPath "$bin/bcpack-tables.bin" -PathType Leaf)){throw 'Run Setup.cmd in the Delusion folder first.'}
$env:LARP_RESOLUTION=if($opt.resolution -match '^\d{3,5}x\d{3,5}$'){$opt.resolution}else{$null}
$env:LARP_FRAME_RATE=if($opt.frame_rate -in '30','40','60','120','240','unlimited'){$opt.frame_rate}else{$null}
$env:LARP_SKIP_INTRO=if(!$Intro){'1'}else{$null}
$env:LARP_MFG_UNLOCKER='0'
$env:LARP_HDR=if($opt.hdr -eq 'on'){'1'}else{'0'}
$env:LARP_WEATHER_FIX=if($opt.weather_fix -eq 'off'){'0'}else{'1'}
$env:LARP_FRAME_WARP=if($opt.frame_warp -eq 'on'){'on'}else{'off'}
$env:LARP_FRAME_GENERATOR=$null
$env:LARP_FRAME_GENERATION=$null
$env:LARP_XESS_FG='off'
if($opt.frame_generation_backend -eq 'off'){ $env:LARP_FRAME_GENERATION='off' }
if($opt.frame_generation_backend -eq 'xess'){
    if($env:LARP_HDR -eq '1' -or $env:LARP_FRAME_WARP -eq 'on'){throw 'XeSS FG requires SDR with Frame Warp off.'}
    if(!(Test-Path -LiteralPath "$bin/xess/libxess_fg.dll")){throw 'Install XeSS in Help and tools first.'}
    $env:LARP_XESS_FG='2';$env:LARP_FRAME_GENERATION='off'
}
foreach($pair in @(@('alias_sharing','LARP_ALIAS_SHARE'),@('present_queue','LARP_PRESENT_QUEUE'),@('lpt_dynamic_pop','LARP_LPT_DYNAMIC_POP'),@('rt_phase_boost','LARP_RT_PHASE_BOOST'))){
    $v=if($opt[$pair[0]] -eq 'on'){'1'}elseif($opt[$pair[0]] -eq 'off'){'0'}else{$null}
    [Environment]::SetEnvironmentVariable($pair[1],$v,'Process')
}
$env:LARP_KEPT_MIPS_MB=if($opt.kept_texture_cache_mb -match '^\d{1,4}$'){$opt.kept_texture_cache_mb}else{$null}
$env:LARP_GANTT_FRAME=if($opt.gantt_frame -match '^\d+$'){$opt.gantt_frame}else{$null}
$env:LARP_PREWARM_TIER=if($opt.low_memory -eq 'on'){'essential'}else{'full'}
$env:LARP_GAME_LANGUAGE=if($opt.game_language -match '^[a-z]{2}(-[a-z]{2})?$'){$opt.game_language}else{$null}
$env:PATH="$bin;$bin\directstorage;$bin\D3D12;$env:PATH"
$logs=Join-Path $here 'logs'
$catalog=Join-Path $env:LARP_CACHE_DIR 'pipelines\created-pipelines.bin'
$prepare=$opt.prepare -ne 'off' -and (Test-Path -LiteralPath $catalog -PathType Leaf)
if($Check){
    [ordered]@{profile=$profile; game=$title;cache=$env:LARP_CACHE_DIR;data=$env:LARP_DATA_DIR;cpu=$env:LARP_CPU_TRIAL;vram=$env:LARP_DELUSION_VRAM;gpu=$env:LARP_DELUSION_GPU;um=$env:LARP_DELUSION_UM;resolution=$env:LARP_RESOLUTION;hdr=$env:LARP_HDR;frame_rate=$env:LARP_FRAME_RATE;frame_generation=$env:LARP_FRAME_GENERATION;prewarm=$env:LARP_PREWARM_TIER;prepare=$prepare;alias=$env:LARP_ALIAS_SHARE;present=$env:LARP_PRESENT_QUEUE;packed=$env:LARP_PACKFILE_CACHE;shader_replace=$env:LARP_SHADER_REPLACE}|ConvertTo-Json -Compress
    exit 0
}
[IO.Directory]::CreateDirectory($logs)|Out-Null
try {$guard=[IO.File]::Open("$logs\play.lock",'OpenOrCreate','ReadWrite','None')}catch [IO.IOException]{exit 1618}
try {
    if(Test-LaunchCancelled){exit 1223}
    if($prepare){
        $prep=if($control){Join-Path $control 'prepare.log'}else{"$logs\prepare.log"}
        $q=Start-Process -FilePath $exe -WorkingDirectory $bin -NoNewWindow -PassThru -ArgumentList @('precompile','--cache-dir',('"'+$env:LARP_CACHE_DIR+'"'),'--tier',$env:LARP_PREWARM_TIER) -RedirectStandardOutput $prep -RedirectStandardError "$prep.err"
        $null=$q.Handle
        while(!$q.WaitForExit(150)){
            if(Test-LaunchCancelled){
                # Terminate only this launch's preparation process tree, including its cache workers.
                if(!$q.HasExited){ & "$env:SystemRoot\System32\taskkill.exe" /PID $q.Id /T /F |Out-Null }
                $q.WaitForExit()
                exit 1223
            }
        }
        if($control){ Copy-Item -LiteralPath $prep -Destination "$logs\prepare.log" -Force; Copy-Item -LiteralPath "$prep.err" -Destination "$logs\prepare.log.err" -Force }
        if($q.ExitCode -ne 0){throw "Shader preparation failed ($($q.ExitCode)). See logs\prepare.log.err."}
    }
    if($control){
        if(Test-LaunchCancelled){exit 1223}
        try{[IO.File]::Open((Join-Path $control 'decision'),'CreateNew').Dispose()}catch [IO.IOException]{exit 1223}
        [IO.File]::Open((Join-Path $control 'started'),'CreateNew').Dispose()
    }
    $log=Join-Path $logs 'play.log'
    $arguments=@('run',('"'+$title+'"'),'--execute','--console',$profile)
    if($opt.stream_budget -match '^\d{3,5}$'){$arguments+=@('--stream-budget',$opt.stream_budget)}
    $arguments+='--'
    $p=Start-Process -FilePath $exe -WorkingDirectory $bin -ArgumentList $arguments -NoNewWindow -PassThru -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    $null=$p.Handle
    $p.WaitForExit()
    $code=$p.ExitCode
    [IO.File]::AppendAllText($log,[IO.File]::ReadAllText("$log.err"))
    exit $code
}finally{$guard.Dispose()}
