<#
.SYNOPSIS
Batch 12 task 4: the Windows twin of scripts/vision-compare.py (no Python on a
stock Windows). Compares the `vision` map of a window with the UIA tree.

.DESCRIPTION
For every visible, named control of the a11y tree (buttons, tabs, menu items,
...) with screen bounds it looks for the vision node that overlaps it most and
reports:
  * label read  - a vision node whose text equals the control's name lies on it
  * IoU > 0.5   - the best-overlapping vision node covers it
and the time `tree --source vision` took. HANGUI_OCR=os|ocrs picks the reader.
Exit 1 when a share is below -MinLabels / -MinIou.

.EXAMPLE
scripts\vision-compare.ps1 'application[name="Notepad"]'
$env:HANGUI_OCR = 'ocrs'; scripts\vision-compare.ps1 'application[name="CalculatorApp"]'
#>
param(
    [Parameter(Mandatory = $true)][string]$Selector,
    [double]$MinLabels = 0,
    [double]$MinIou = 0,
    [string]$Hangui = $(if ($env:HANGUI) { $env:HANGUI } else { 'hangui' }),
    [switch]$Quiet
)
$ErrorActionPreference = 'Stop'

$Controls = @('button', 'toggle_button', 'check_box', 'radio_button', 'combo_box', 'tab',
    'menu_item', 'link', 'list_item', 'tree_item', 'text', 'heading')

# Windows PowerShell 5.1 drops the `"` inside an argument to a native program
# unless it is written `\"` (PowerShell 7.3+ passes it as it is).
$Arg = if ($PSVersionTable.PSVersion -lt [version]"7.3") { $Selector -replace '"', '\"' } else { $Selector }

function Get-Tree([string]$source) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $json = & $Hangui tree --source $source $Arg --format json
    if ($LASTEXITCODE -ne 0) { throw "hangui tree --source $source failed ($LASTEXITCODE)" }
    $watch.Stop()
    $data = ($json -join "`n") | ConvertFrom-Json
    return @{ Roots = @($data); Seconds = $watch.Elapsed.TotalSeconds }
}

function Get-Nodes($nodes) {
    foreach ($node in $nodes) {
        $node
        if ($node.children) { Get-Nodes $node.children }
    }
}

function Get-Norm([string]$text) {
    if (-not $text) { return '' }
    return (($text -replace '&', '') -replace '\s+', ' ').Trim().ToLowerInvariant()
}

function Get-Iou($a, $b) {
    $x0 = [Math]::Max($a.x, $b.x); $y0 = [Math]::Max($a.y, $b.y)
    $x1 = [Math]::Min($a.x + $a.w, $b.x + $b.w); $y1 = [Math]::Min($a.y + $a.h, $b.y + $b.h)
    if ($x1 -le $x0 -or $y1 -le $y0) { return 0.0 }
    $inter = ($x1 - $x0) * ($y1 - $y0)
    return $inter / ($a.w * $a.h + $b.w * $b.h - $inter)
}

$truth = Get-Tree 'a11y'
$seen = Get-Tree 'vision'
$vision = @(Get-Nodes $seen.Roots | Where-Object {
        $_.bounds -and $_.role -ne 'application' -and $_.role -ne 'window' })
$controls = @(Get-Nodes $truth.Roots | Where-Object {
        $Controls -contains $_.role -and $_.states -contains 'showing' -and
        (Get-Norm $_.name) -and $_.bounds -and $_.bounds.w -gt 0 -and $_.bounds.h -gt 0 })
if ($controls.Count -eq 0) { throw 'the a11y map has no named control with bounds to compare' }

$labels = 0; $overlaps = 0
foreach ($control in $controls) {
    $b = $control.bounds
    $best = $null; $bestIou = 0.0
    $name = Get-Norm $control.name
    $read = $false
    foreach ($v in $vision) {
        $iou = Get-Iou $b $v.bounds
        if ($iou -gt $bestIou) { $bestIou = $iou; $best = $v }
        $text = if ($v.name) { $v.name } else { $v.value }
        if ($iou -gt 0 -and (Get-Norm $text) -eq $name) { $read = $true }
    }
    if ($read) { $labels++ }
    if ($bestIou -gt 0.5) { $overlaps++ }
    if (-not $Quiet) {
        $shown = if ($best) { "$($best.role) `"$($best.name)`"" } else { '-' }
        '{0,-40}{1,-40}{2,6:N2}  {3}' -f "$($control.role) '$($control.name)'", $shown, $bestIou,
            $(if ($read) { 'yes' } else { 'NO' })
    }
}
$total = $controls.Count
''
'{0} controls: labels read {1}/{0} ({2:N0}%), IoU > 0.5 {3}/{0} ({4:N0}%); tree --source vision {5:N2} s (OCR {6})' -f `
    $total, $labels, (100 * $labels / $total), $overlaps, (100 * $overlaps / $total), $seen.Seconds,
    $(if ($env:HANGUI_OCR) { $env:HANGUI_OCR } else { 'default' })
if ($labels / $total -lt $MinLabels -or $overlaps / $total -lt $MinIou) {
    'FAIL: below the required share'
    exit 1
}
