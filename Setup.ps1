param(
    [string]$SourceZip,
    [string]$WorkDir,
    [string]$TargetDir,
    [switch]$Offline,
    [switch]$CheckOnly
)
# Build the engine only from the pinned source set. No upstream executable is run.
$ErrorActionPreference='Stop'
$homeDir=$PSScriptRoot
$revision='5c6340cd221b5b738eb7d7e24cb888c097bac423'
if(!$WorkDir){$WorkDir=Join-Path $env:LOCALAPPDATA 'Delusion\build\rc1'}
if(!$TargetDir){$TargetDir=Join-Path $WorkDir 'target'}
if(!$SourceZip){$SourceZip=Join-Path $WorkDir 'lmb-source.zip'}
function Check-Tool([string]$Tool){
    if(!(Get-Command $Tool -ErrorAction SilentlyContinue)){throw "Missing $Tool. See the Requirements section of README.md."}
}
function Check-Inputs([string]$Manifest,[string]$Folder) {
    $map=Get-Content -LiteralPath $Manifest -Raw | ConvertFrom-Json
    foreach($item in $map.psobject.Properties){
        $path=Join-Path $Folder $item.Name
        if((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $item.Value){throw "Unexpected contents for $($item.Name)"}
    }
}
function Copy-CheckedFile([string]$From,[string]$To) {
    $null=[IO.Directory]::CreateDirectory((Split-Path -Parent $To))
    if(Test-Path -LiteralPath $To){
        if((Get-FileHash -LiteralPath $From).Hash -eq (Get-FileHash -LiteralPath $To).Hash){return}
        throw "Different file already exists at $To. Use a new empty folder."
    }
    [IO.File]::Copy($From,$To,$false)
}
if(!$CheckOnly){Check-Tool 'cargo.exe'}
Check-Tool 'git.exe'
if(!$CheckOnly -and !(Test-Path -LiteralPath "$homeDir/Delusion.exe" -PathType Leaf)){
    throw 'Build the launcher first using tools\Build-Launcher.ps1 or use the Windows release ZIP.'
}
if(!$CheckOnly -and (Test-Path -LiteralPath "$homeDir/bin/larp.exe")){
    throw 'An engine is already installed. Start Delusion.exe or extract this release to a fresh folder.'
}
$null=[IO.Directory]::CreateDirectory($WorkDir)
if(!(Test-Path -LiteralPath $SourceZip -PathType Leaf)){
    if($Offline){throw 'Offline setup needs -SourceZip with the LMB 0.6.3 source archive.'}
    Write-Host 'Downloading the pinned open-source LMB 0.6.3 source archive...'
    $ProgressPreference='SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -UseBasicParsing -Uri "https://codeload.github.com/larp-more-better/larp-more-better/zip/$revision" -OutFile $SourceZip
}
$engine=Join-Path $WorkDir ('source-'+[guid]::NewGuid().ToString('N').Substring(0,10))
$null=[IO.Directory]::CreateDirectory($engine)
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip=[IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $SourceZip).Path)
try {
    Write-Host 'Verifying the engine sources and format data...'
    $rootEntry=@($zip.Entries | Where-Object { $_.FullName -match '^[^/]+/Cargo\.toml$' })
    if($rootEntry.Count -ne 1){throw 'This ZIP is not an LMB source archive.'}
    $prefix=$rootEntry[0].FullName.Split('/')[0]+'/'
    $manifest=Get-Content -LiteralPath "$homeDir/engine/inputs.json" -Raw |ConvertFrom-Json
    foreach($item in $manifest.psobject.Properties){
        $rel=$item.Name
        if($rel -notmatch '^[a-zA-Z0-9_.\-/]+$' -or $rel.StartsWith('/') -or $rel.Contains('..')){throw "Invalid source path $rel"}
        $entry=$zip.GetEntry($prefix+$rel)
        if(!$entry -or $entry.Length -gt 4MB){throw "Missing or invalid source $rel"}
        $path=Join-Path $engine $rel
        $null=[IO.Directory]::CreateDirectory((Split-Path -Parent $path))
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$path,$false)
    }
}finally{$zip.Dispose()}
Check-Inputs "$homeDir/engine/inputs.json" $engine
foreach($file in 'controller_bindings.rs','languages.rs','localization.rs','locales.tsv','mods.rs','save_format.rs'){
    Copy-CheckedFile "$homeDir/crates/larp-core/src/$file" "$engine/crates/larp-core/src/$file"
}
$patch=Join-Path $homeDir 'engine/delusion.patch'
Push-Location -LiteralPath $engine
try {
    & git.exe -c core.autocrlf=false apply --whitespace=nowarn --check $patch
    if($LASTEXITCODE){throw 'The source patch does not match this archive.'}
    & git.exe -c core.autocrlf=false apply --whitespace=nowarn $patch
    if($LASTEXITCODE){throw 'Engine patch failed.'}
    Check-Inputs "$homeDir/engine/expected.json" $engine
    if($CheckOnly){Write-Host 'Source check passed.'; return}
    Copy-CheckedFile "$homeDir/tools/build-menu.ps1" "$engine/tools/build-menu.ps1"
    Write-Host 'Compiling the menu shaders...'
    & "$engine/tools/build-menu.ps1"
    $env:CARGO_TARGET_DIR=$TargetDir
    $env:CARGO_ENCODED_RUSTFLAGS=$null
    $env:RUSTFLAGS='-C target-cpu=x86-64-v3 -C link-arg=/OPT:REF -C link-arg=/OPT:NOICF -C link-arg=/PDBALTPATH:%_PDB%'
    $cargoArgs=@('build','--locked','--release','-p','larp','--bin','larp','-j','4')
    if($Offline){$cargoArgs+='--offline'}
    Write-Host 'Building Delusion locally. A first build can take several minutes.'
    & cargo.exe @cargoArgs
    if($LASTEXITCODE){throw 'Engine compilation failed. Check README.md for the Windows build prerequisites.'}
    foreach($file in 'defaults.ps1','install-directstorage.ps1','install-set.ps1','launch.ps1','libraries.ps1'){
        Copy-CheckedFile "$homeDir/package/bin/$file" "$homeDir/bin/$file"
    }
    Copy-CheckedFile "$engine/packaging/shader_tune_table.json" "$homeDir/bin/shader_tune_table.json"
    Copy-CheckedFile "$engine/crates/larp-formats/src/bcpack-tables.bin" "$homeDir/bin/bcpack-tables.bin"
    if(!(Test-Path -LiteralPath "$homeDir/bindings.ini")){Copy-CheckedFile "$homeDir/package/bindings.ini" "$homeDir/bindings.ini"}
    Copy-CheckedFile "$TargetDir/release/larp.exe" "$homeDir/bin/larp.exe"
}finally{Pop-Location}
Write-Host 'Done. Open Delusion.exe and install the required libraries on its Setup screen.'
