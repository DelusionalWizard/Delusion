$ErrorActionPreference='Stop'
$root=Split-Path -Parent $PSScriptRoot
if(Test-Path -LiteralPath "$root/Delusion.exe"){throw 'Build in a new source folder.'}
Push-Location $root
try {
    $env:CARGO_TARGET_DIR=Join-Path $root 'launcher/target'
    $env:CARGO_ENCODED_RUSTFLAGS=@("--remap-path-prefix=$env:USERPROFILE=/user","--remap-path-prefix=$((Get-Location).Path)=/delusion",'-C','link-arg=/PDBALTPATH:%_PDB%') -join [char]31
    $env:RUSTFLAGS=$null
    cargo.exe build --manifest-path launcher/Cargo.toml --release --locked
    if($LASTEXITCODE){throw 'Launcher build failed'}
    [IO.File]::Copy("$root/launcher/target/release/delusion-launcher.exe","$root/Delusion.exe",$false)
}finally{Pop-Location}
