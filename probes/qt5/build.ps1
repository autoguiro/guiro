<#
.SYNOPSIS
Builds the Qt 5 probe for Windows (batch 12): guiro_qt5_probe.dll.

.DESCRIPTION
Needs MSVC (Visual Studio or Build Tools with the C++ workload) and a Qt 5 SDK
for MSVC of the target's minor version: $Qt5Dir holds include\ and lib\
(e.g. C:\Qt\5.15.2\msvc2019_64). The DLL links the target's Qt import
libraries, so build it against the same minor release the application ships
(guiro picks a build by that: $GUIRO_PROBE_DIR\qt5\<major.minor>\).

The application loads the probe with its own Qt DLLs and the MSVC runtime
(/MD): build with the toolset its Qt was built with (msvc2017/2019: v14x,
binary compatible).

NOT YET RUN on a stand (PROGRESS.md, batch 12 debt): the owner's machine has
no Qt 5 SDK for MSVC and no Qt 5 application.

.EXAMPLE
probes\qt5\build.ps1 -Qt5Dir C:\Qt\5.15.2\msvc2019_64 -Out $env:LOCALAPPDATA\guiro\probes\qt5\5.15\guiro_qt5_probe.dll
#>
param(
    [Parameter(Mandatory = $true)][string]$Qt5Dir,
    [string]$Out = 'guiro_qt5_probe.dll'
)
$ErrorActionPreference = 'Stop'

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'MSVC (C++ build tools) not found' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'

$src = Join-Path $PSScriptRoot 'guiro_qt5_probe.cpp'
$inc = Join-Path $Qt5Dir 'include'
$lib = Join-Path $Qt5Dir 'lib'
$outDir = Split-Path -Parent ([IO.Path]::GetFullPath($Out))
New-Item -ItemType Directory -Force $outDir | Out-Null
$obj = Join-Path ([IO.Path]::GetTempPath()) "guiro_qt5_probe-$PID.obj"

$includes = @('', 'QtCore', 'QtGui', 'QtWidgets', 'QtNetwork', 'QtQuick', 'QtQml') |
    ForEach-Object { "/I`"$((Join-Path $inc $_).TrimEnd('\'))`"" }
# TrimEnd: Join-Path with '' ends in '\', and '\"' escapes the closing quote
# for cl, which then swallows the rest of the command line.
$libs = 'Qt5Core.lib Qt5Gui.lib Qt5Widgets.lib Qt5Network.lib Qt5Quick.lib Qt5Qml.lib'
# /Zc:__cplusplus and /permissive- as Qt 5.15 requires; QT_NO_DEBUG matches a
# release Qt; /MD links the same CRT as the Qt DLLs.
# msvc-stdext.h: Qt 5.9 headers need stdext iterators that newer MSVC lacks.
$shim = Join-Path $PSScriptRoot 'msvc-stdext.h'
$cl = "cl /nologo /LD /O2 /EHsc /MD /std:c++17 /Zc:__cplusplus /permissive- " +
      "/FI`"$shim`" /DQT_NO_DEBUG /DUNICODE /D_UNICODE $($includes -join ' ') `"$src`" " +
      "/Fo`"$obj`" /Fe`"$Out`" /link /LIBPATH:`"$lib`" $libs"
# Everything to stdout: in Windows PowerShell 5.1 a native program's stderr
# under ErrorActionPreference=Stop is a terminating error, and vcvars64.bat
# writes "'vswhere.exe' is not recognized" there on a normal machine.
cmd /c "`"$vcvars`" >nul 2>&1 && $cl 2>&1"
if ($LASTEXITCODE -ne 0) { throw "cl failed ($LASTEXITCODE)" }
Remove-Item -ErrorAction SilentlyContinue $obj, ([IO.Path]::ChangeExtension($Out, '.exp')), ([IO.Path]::ChangeExtension($Out, '.lib'))
"built $Out"
