<#
.SYNOPSIS
Acceptance for batch 12 on Windows: actions over UIA patterns, SendInput,
window capture and the vision source, against Notepad and Settings.

.DESCRIPTION
Notepad (Windows 11, English UI): set_value, `type --into` (Unicode input),
key ctrl+a, the Edit menu opened by ExpandCollapse and "Select all" invoked
from it, the `via: input` fallback and --no-fallback refusing it, screenshots
of the window and of an element, and the window read by `tree --source vision`.
Settings: two sections opened through SelectionItem, each page title read.

Runs on Windows PowerShell 5.1 and PowerShell 7. Starts Notepad and Settings
when they are not running; works in Notepad's first window and leaves its text
changed. Exit 1 on any failed step.

.EXAMPLE
$env:HANGUI = "$PWD\target\debug\hangui.exe"; scripts\e2e-windows.ps1
1..3 | ForEach-Object { scripts\e2e-windows.ps1 -Quiet; if ($LASTEXITCODE) { break } }
#>
param(
    [string]$Hangui = $(if ($env:HANGUI) { $env:HANGUI } else { 'hangui' }),
    [string]$Out = (Join-Path ([IO.Path]::GetTempPath()) 'hangui-e2e-windows'),
    [switch]$Quiet
)
# Native stderr must not turn into a terminating error under 5.1.
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force $Out | Out-Null
$script:failed = 0

# Windows PowerShell 5.1 drops a `"` inside an argument to a native program
# unless it is written `\"` (PowerShell 7.3+ passes it as it is).
$OldQuoting = $PSVersionTable.PSVersion -lt [version]'7.3'
function Q([string]$arg) { if ($OldQuoting) { $arg -replace '"', '\"' } else { $arg } }

function Step([string]$text) { Write-Host "`n== $text" }
function Say([string]$text) { if (-not $Quiet -or $text -like 'FAILED*') { Write-Host "   $text" } }
function Fail([string]$text) { Say "FAILED: $text"; $script:failed = 1 }

# Runs hangui, prints the command and its output; returns the exit code.
function Hg {
    $shown = ($args | ForEach-Object { if ($_ -match '\s|"') { "'$_'" } else { $_ } }) -join ' '
    Say "`$ hangui $shown"
    $quoted = $args | ForEach-Object { Q $_ }
    $output = & $Hangui @quoted 2>&1
    $code = $LASTEXITCODE
    foreach ($line in $output) { Say "  $line" }
    return $code
}
function Run { $code = Hg @args; if ($code -ne 0) { Fail "exit $code" } }
function Expect-Exit([int]$want) {
    $rest = $args
    $code = Hg @rest
    if ($code -ne $want) { Fail "exit $code, expected $want" }
}

function Get-Json([string]$selector) {
    $json = & $Hangui inspect (Q $selector) --format json 2>$null
    if ($LASTEXITCODE -ne 0) { return $null }
    return ($json -join "`n") | ConvertFrom-Json
}
# A RichEdit value ends lines with `r; compare without line-end differences.
function Norm([string]$text) { if ($null -eq $text) { '' } else { ($text -replace "`r`n?", "`n").TrimEnd("`n") } }
function Expect-Value([string]$selector, [string]$want) {
    $got = ''
    for ($i = 0; $i -lt 15; $i++) {
        $node = Get-Json $selector
        $got = if ($node) { Norm $node.value } else { '' }
        if ($got -eq $want) { Say "value = '$got'"; return }
        Start-Sleep -Milliseconds 200
    }
    Fail "value = '$got', expected '$want'"
}
function Expect-Png([string]$path) {
    if (-not (Test-Path $path)) { Fail "$path not written"; return }
    $bytes = [IO.File]::ReadAllBytes($path)
    if ($bytes.Length -lt 24 -or $bytes[1] -ne 0x50 -or $bytes[2] -ne 0x4E -or $bytes[3] -ne 0x47) { Fail "$path is not a PNG"; return }
    $w = ([int]$bytes[16] -shl 24) -bor ([int]$bytes[17] -shl 16) -bor ([int]$bytes[18] -shl 8) -bor $bytes[19]
    $h = ([int]$bytes[20] -shl 24) -bor ([int]$bytes[21] -shl 16) -bor ([int]$bytes[22] -shl 8) -bor $bytes[23]
    Say "$path`: ${w}x$h, $($bytes.Length) bytes"
    if ($w -lt 50 -or $h -lt 50) { Fail "$path is too small" }
}

$Notepad = 'application[name="Notepad"]'
$Win = "$Notepad > window:nth(1)"
$Doc = "$Win >> document"
$Text = 'Hello, мир 123'
$Settings = 'application[name="SystemSettings"]'

Step 'doctor: UIA, input, capture, ocr'
& $Hangui doctor 2>&1 | Where-Object { $_ -match 'uia|input|capture|ocr|a11y' } | ForEach-Object { Say "$_" }

Step 'Notepad is in the UIA tree'
if (-not (Get-Process notepad -ErrorAction SilentlyContinue)) { Start-Process notepad.exe }
if ((Hg wait $Doc --timeout 15000) -ne 0) { Write-Host "Notepad never showed its editor"; exit 1 }

Step 'set_value, then type Unicode text into the editor (SendInput)'
# 5.1 drops an empty argument: --value= keeps it.
Run do set_value $Doc --value=
Expect-Value $Doc ''
Run type $Text --into $Doc
Expect-Value $Doc $Text

Step 'key ctrl+a, then type over the selection'
Run key ctrl+a
Run type 'Second'
Expect-Value $Doc 'Second'

Step 'Edit menu: expand, invoke "Select all", type over the selection'
Run do expand "$Win >> menu_item[name=""Edit""]"
$SelectAll = "$Notepad >> menu_item[name=""Select all""]"
if ((Hg wait $SelectAll --timeout 5000) -ne 0) {
    Fail 'the Edit menu did not show "Select all"'
} else {
    Run do invoke $SelectAll
    Start-Sleep -Milliseconds 300
    Run type 'Third'
    Expect-Value $Doc 'Third'
}

Step 'the via: input fallback, and --no-fallback refusing it (exit 5)'
$Status = "$Win >> text[name$=""characters""]"
Expect-Exit 5 do invoke $Status --no-fallback
Run do invoke $Status

Step 'screenshot of the window and of the editor (PrintWindow)'
Run screenshot --app Notepad -o "$Out\notepad.png"
Expect-Png "$Out\notepad.png"
Run screenshot $Doc -o "$Out\editor.png"
Expect-Png "$Out\editor.png"

Step 'the Notepad window read by the vision source'
$watch = [Diagnostics.Stopwatch]::StartNew()
$vision = & $Hangui tree --source vision (Q $Notepad) 2>&1
$code = $LASTEXITCODE
$watch.Stop()
Say ("tree --source vision: {0:N1} s, {1} lines" -f $watch.Elapsed.TotalSeconds, @($vision).Count)
if ($code -ne 0) { Fail "exit $code" }
foreach ($word in 'File', 'Edit', 'View') {
    if (-not ($vision | Select-String -SimpleMatch """$word""" -Quiet)) { Fail "vision did not read ""$word""" }
}

Step 'Settings: open two sections and read each page title'
if (-not (Get-Process SystemSettings -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0)) {
    Start-Process 'ms-settings:'
}
$Nav = "$Settings >> list_item[name=""System""]"
if ((Hg wait $Nav --timeout 15000) -ne 0) {
    Fail 'Settings never showed its navigation'
} else {
    foreach ($section in 'Time & language', 'System') {
        Run do select "$Settings >> list_item[name=""$section""]"
        $title = "$Settings >> button[name=""$section""] > text"
        if ((Hg wait $title --timeout 5000) -ne 0) { Fail "no page title ""$section""" }
        else { Say "page title: $((Get-Json $title).name)" }
    }
}

if ($script:failed) { Write-Host "`nFAIL"; exit 1 }
Write-Host "`nPASS"
exit 0
