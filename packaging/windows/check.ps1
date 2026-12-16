# Batch 31: installs guiro-<version>-windows-<arch>-setup.exe from packages\
# for this user, uses it, installs it again and removes it.
param([Parameter(Mandatory)][string]$Arch)
$ErrorActionPreference = "Stop"

$setup = Get-Item "packages\guiro-*-windows-$Arch-setup.exe"
$version = $setup.Name -replace '^guiro-(.*)-windows-.*$', '$1'
$folder = "$env:LOCALAPPDATA\Programs\guiro"
function Install {
    $log = "$env:RUNNER_TEMP\setup.log"
    $done = Start-Process $setup.FullName -Wait -PassThru -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/LOG=$log"
    if ($done.ExitCode -ne 0) { Get-Content $log; throw "setup: exit $($done.ExitCode)" }
}
function UserPath { [Environment]::GetEnvironmentVariable("Path", "User") }
$pathBefore = UserPath

Install
if ((UserPath) -split ";" -notcontains $folder) { throw "not in the user's Path: $(UserPath)" }
$env:PATH = "$folder;$env:PATH"
$env:MSYS_NO_PATHCONV = "1"
& "$env:ProgramFiles\Git\bin\bash.exe" packaging/check.sh $version tests/fixtures/sample-app.json
if ($LASTEXITCODE -ne 0) { throw "check.sh: exit $LASTEXITCODE" }

$config = guiro config path
$others = (Get-Acl $config).Access | Where-Object {
    $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value -notin @(
        [Security.Principal.WindowsIdentity]::GetCurrent().User.Value, "S-1-5-18", "S-1-5-32-544")
}
if ($others) { throw "others can open ${config}: $($others | Out-String)" }

$token = guiro token
Install
if ((guiro token) -ne $token) { throw "the upgrade replaced the token" }
if (((UserPath) -split ";" | Where-Object { $_ -eq $folder }).Count -ne 1) { throw "twice in Path: $(UserPath)" }

Start-Process "$folder\unins000.exe" -Wait -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"
# The uninstaller finishes in a copy of itself.
for ($i = 0; $i -lt 50 -and (Test-Path "$folder\guiro.exe"); $i++) { Start-Sleep -Milliseconds 200 }
if (Test-Path "$folder\guiro.exe") { throw "guiro.exe is still there" }
for ($i = 0; $i -lt 50 -and (UserPath) -split ";" -contains $folder; $i++) { Start-Sleep -Milliseconds 200 }
if ("$(UserPath)".TrimEnd(";") -ne "$pathBefore".TrimEnd(";")) { throw "Path was '$pathBefore', is '$(UserPath)'" }
if (-not (Test-Path $config)) { throw "the user's config is gone" }
"ok: $($setup.Name)"
