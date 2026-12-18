param([string]$OutDir = (Join-Path $PSScriptRoot '..\..\..\target\release'))
$ErrorActionPreference='Stop'
$kit=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10'
$sdk=Get-ChildItem "$kit\Include" -Directory | Where-Object {Test-Path "$($_.FullName)\um\windows.h"} | Sort-Object {[version]$_.Name} -Descending|Select-Object -First 1
if(!$sdk){throw 'Windows 10 SDK required'}
$inc=$sdk.FullName
$lib="$kit\Lib\$($sdk.Name)"
$argsC=@('--target=x86_64-pc-windows-msvc','-fms-extensions','-ffreestanding','-O2','-Wall','-Werror','-isystem',"$inc\um",'-isystem',"$inc\shared",'-isystem',"$inc\ucrt",'-isystem',"$inc\winrt")
$where=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio\Installer\vswhere.exe'
if(Test-Path $where){
  $vc=& $where -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
  if($vc){
    $hdr=Get-ChildItem "$vc/VC/Tools/MSVC/*/include/excpt.h" |Sort-Object FullName -Descending |Select-Object -First 1
    if($hdr){$argsC+=@('-isystem',$hdr.DirectoryName)}
  }
}
$build=(New-Item -ItemType Directory -Force -Path $OutDir).FullName
Push-Location $PSScriptRoot
try{
 clang++ @argsC -std=c++17 -fno-exceptions -fno-rtti -c MediaHost.cpp -o "$build\MediaHost.obj"
 if($LASTEXITCODE){throw 'MediaHost compile'}
 llvm-rc /no-preprocess /c 65001 /fo "$build\MediaHost.res" MediaHost.rc
 if($LASTEXITCODE){throw 'MediaHost manifest'}
 lld-link /entry:mediaHost /subsystem:windows /nodefaultlib "/out:$build\WinRustMedia.exe" "$build\MediaHost.obj" "$build\MediaHost.res" "/libpath:$lib\um\x64" user32.lib shell32.lib kernel32.lib ole32.lib runtimeobject.lib version.lib wintrust.lib crypt32.lib
 if($LASTEXITCODE){throw 'MediaHost link'}
}finally{Pop-Location}
