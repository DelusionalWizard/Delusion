param([string]$Dxc)
$ErrorActionPreference='Stop'
if(!$Dxc){
    $found=Get-Command dxc.exe -ErrorAction SilentlyContinue
    if($found){$Dxc=$found.Source}else{
        $Dxc=Get-ChildItem -Path (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin/10.*/x64/dxc.exe') -File |Sort-Object FullName -Descending|Select-Object -First 1 -ExpandProperty FullName
    }
}
if(!$Dxc){throw 'Install the Windows SDK with DirectX Shader Compiler or pass -Dxc.'}
$ui=Join-Path (Split-Path -Parent $PSScriptRoot) 'crates/larp-ui-d3d12'
$source=Join-Path $ui 'hlsl'
$dest=Join-Path $ui 'dxil'
[IO.Directory]::CreateDirectory($dest)|Out-Null
function Build-MenuShader([string]$Name,[string]$Target,[string]$Entry,[string]$File) {
    $argsList=@('-nologo','-HV','2021','-O3','-Qstrip_debug','-Qstrip_reflect','-WX','-T',$Target,'-E',$Entry,'-I',$source)
    if($Name -eq 'resolve'){$argsList+=@('-D','RESOLVE_ENTRY')}
    & $Dxc @argsList -Fo "$dest/$Name.dxil" "$source/$File"
    if($LASTEXITCODE){throw "Compilation failed for $Name"}
    if($Name -ne 'ui_ps'){
        & $Dxc -nologo -dumpbin -extractrootsignature -Fo "$dest/$Name.rootsig" "$dest/$Name.dxil" | Out-Null
        if($LASTEXITCODE -or !(Test-Path "$dest/$Name.rootsig")){throw "Root signature failed for $Name"}
    }
}
Build-MenuShader ui_vs vs_6_0 vs_quad ui.hlsl
Build-MenuShader ui_ps ps_6_0 ps_ui ui.hlsl
Build-MenuShader glass_down cs_6_0 cs_down glass.hlsl
Build-MenuShader glass_up cs_6_0 cs_up glass.hlsl
Build-MenuShader resolve cs_6_0 cs_resolve resolve.hlsl

$lines=Get-ChildItem -LiteralPath $dest -File |Where-Object Extension -in '.dxil','.rootsig' |Sort-Object Name |ForEach-Object { (Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant()+'  '+$_.Name }
if($lines.Count -ne 9){throw "Unexpected menu shader output"}
[IO.File]::WriteAllText("$dest/SHA256SUMS",($lines -join [char]10)+[char]10,[Text.Encoding]::ASCII)
