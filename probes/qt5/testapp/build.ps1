<#
.SYNOPSIS
Builds the probe's test application for Windows: hangui_qt5_testapp.exe.

.DESCRIPTION
Same requirements as ..\build.ps1: MSVC and a Qt 5 SDK for MSVC in $Qt5Dir
(include\, lib\, bin\). The program is linked against the SDK's Qt and, unless
-NoDeploy, windeployqt copies the Qt DLLs and the platform plugin next to it,
so `hangui launch -- <dir>\hangui_qt5_testapp.exe` starts it without PATH.

.EXAMPLE
probes\qt5\testapp\build.ps1 -Qt5Dir $HOME\Qt\5.15.2\msvc2019_64 -Out $env:TEMP\qt5app\hangui_qt5_testapp.exe
#>
param(
    [Parameter(Mandatory = $true)][string]$Qt5Dir,
    [string]$Out = 'hangui_qt5_testapp.exe',
    [switch]$NoDeploy
)
$ErrorActionPreference = 'Stop'

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'MSVC (C++ build tools) not found' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'

$src = Join-Path $PSScriptRoot 'hangui_qt5_testapp.cpp'
$inc = Join-Path $Qt5Dir 'include'
$lib = Join-Path $Qt5Dir 'lib'
$Out = [IO.Path]::GetFullPath($Out)
$outDir = Split-Path -Parent $Out
New-Item -ItemType Directory -Force $outDir | Out-Null
$obj = Join-Path ([IO.Path]::GetTempPath()) "hangui_qt5_testapp-$PID.obj"

$includes = @('', 'QtCore') | ForEach-Object { "/I`"$((Join-Path $inc $_).TrimEnd('\'))`"" }
$libs = 'Qt5Core.lib Qt5Gui.lib Qt5Widgets.lib Qt5Network.lib Qt5Quick.lib Qt5Qml.lib'
# A console program (stdout of the test app is read by the e2e scripts); /MD
# and QT_NO_DEBUG as for the probe.
$cl = "cl /nologo /O2 /EHsc /MD /std:c++17 /Zc:__cplusplus /permissive- " +
      "/DQT_NO_DEBUG /DUNICODE /D_UNICODE $($includes -join ' ') `"$src`" " +
      "/Fo`"$obj`" /Fe`"$Out`" /link /LIBPATH:`"$lib`" $libs"
# stderr into stdout: see ..\build.ps1 (Windows PowerShell 5.1 and vcvars64.bat).
cmd /c "`"$vcvars`" >nul 2>&1 && $cl 2>&1"
if ($LASTEXITCODE -ne 0) { throw "cl failed ($LASTEXITCODE)" }
Remove-Item -ErrorAction SilentlyContinue $obj

if (-not $NoDeploy) {
    $deploy = Join-Path $Qt5Dir 'bin\windeployqt.exe'
    # --qmldir: the QML is inline in the program, so hand windeployqt a file
    # with its one import; it then deploys QtQuick.2 and the DLLs that plugin
    # needs. --no-translations keeps the folder small.
    $qmlDir = Join-Path ([IO.Path]::GetTempPath()) "hangui_qt5_testapp-qml-$PID"
    New-Item -ItemType Directory -Force $qmlDir | Out-Null
    Set-Content -Encoding ascii (Join-Path $qmlDir 'main.qml') "import QtQuick 2.0`nItem {}"
    cmd /c "`"$vcvars`" >nul 2>&1 && `"$deploy`" --release --no-translations --no-compiler-runtime --qmldir `"$qmlDir`" `"$Out`" >nul 2>&1"
    if ($LASTEXITCODE -ne 0) { throw "windeployqt failed ($LASTEXITCODE)" }
    Remove-Item -Recurse -Force $qmlDir
}
"built $Out"
