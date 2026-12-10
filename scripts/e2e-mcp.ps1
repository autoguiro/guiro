<#
.SYNOPSIS
The Windows twin of scripts/e2e-mcp.py (batch 12: `hangui mcp` works on
Windows with no change in hangui-mcp, decision D2).

.DESCRIPTION
An MCP client in PowerShell only: it starts `hangui mcp`, calls `list_apps`,
`snapshot`, `act` on the refs of the keys and `inspect` on the display, the
way a model does, and prints every call and answer. The defaults address the
Windows 11 Calculator (English UI): 17 x 23 = 391, the display is the heading
"Display is 391". Starts the Calculator when it is not running.

.EXAMPLE
$env:HANGUI = "$PWD\target\debug\hangui.exe"; scripts\e2e-mcp.ps1
#>
param(
    [string]$Hangui = $(if ($env:HANGUI) { $env:HANGUI } else { 'hangui' }),
    [string]$App = 'CalculatorApp',
    [string[]]$Keys = @('One', 'Seven', 'Multiply by', 'Two', 'Three', 'Equals'),
    [string]$Expect = '391',
    [string]$Display = 'heading[name^="Display is"]'
)
$ErrorActionPreference = 'Stop'

if ($App -eq 'CalculatorApp' -and -not (Get-Process CalculatorApp -ErrorAction SilentlyContinue)) {
    Start-Process calc.exe
    Start-Sleep -Seconds 3
}

$info = New-Object Diagnostics.ProcessStartInfo
$info.FileName = (Get-Command $Hangui).Source
$info.Arguments = 'mcp'
$info.UseShellExecute = $false
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$utf8 = New-Object Text.UTF8Encoding $false
$info.StandardOutputEncoding = $utf8
$proc = [Diagnostics.Process]::Start($info)
# .NET Framework has no StandardInputEncoding: write UTF-8 to the raw stream.
$stdin = New-Object IO.StreamWriter($proc.StandardInput.BaseStream, $utf8)
$script:nextId = 0

function Send-Rpc([string]$method, $params, [switch]$Notify) {
    $message = [ordered]@{ jsonrpc = '2.0'; method = $method }
    if ($null -ne $params) { $message.params = $params }
    if (-not $Notify) { $script:nextId++; $message.id = $script:nextId }
    $stdin.WriteLine(($message | ConvertTo-Json -Depth 10 -Compress))
    $stdin.Flush()
    if ($Notify) { return }
    while ($true) {
        $line = $proc.StandardOutput.ReadLine()
        if ($null -eq $line) { throw 'hangui mcp closed its stdout' }
        $reply = $line | ConvertFrom-Json
        if ($reply.id -eq $script:nextId) { return $reply }
    }
}

function Invoke-Tool([string]$name, [hashtable]$arguments = @{}) {
    Write-Host "> $name $($arguments | ConvertTo-Json -Compress)"
    $reply = Send-Rpc 'tools/call' @{ name = $name; arguments = $arguments }
    if ($reply.error) { throw "FAIL: $name -> $($reply.error.message)" }
    $result = $reply.result
    $text = (@($result.content) | Where-Object type -eq 'text' | ForEach-Object text) -join "`n"
    $images = @($result.content | Where-Object type -eq 'image').Count
    $shown = if ($text.Length -lt 1500) { $text } else { $text.Substring(0, 1500) + "`n..." }
    Write-Host ('< ' + ($shown -replace "`n", "`n  ") + $(if ($images) { "`n  (+$images image)" } else { '' }))
    if ($result.isError) { throw "FAIL: $name answered an error" }
    return $text
}

try {
    $init = Send-Rpc 'initialize' @{
        protocolVersion = '2025-06-18'
        capabilities = @{}
        clientInfo = @{ name = 'e2e-mcp'; version = '0' }
    }
    Write-Host "initialize: $($init.result.serverInfo | ConvertTo-Json -Compress)"
    Send-Rpc 'notifications/initialized' $null -Notify

    $apps = Invoke-Tool 'list_apps'
    $match = [regex]::Match($apps, "(?m)^`"$([regex]::Escape($App))`"(?: `"[^`"]*`")? pid (\d+)")
    if (-not $match.Success) { throw "FAIL: $App is not running" }
    $appPid = $match.Groups[1].Value

    $snapshot = Invoke-Tool 'snapshot' @{ app = $appPid }
    $refs = @{}
    foreach ($m in [regex]::Matches($snapshot, '(?m)^\s*\[(e\d+)\] (?:button|toggle_button) "([^"]*)"')) {
        if (-not $refs.ContainsKey($m.Groups[2].Value)) { $refs[$m.Groups[2].Value] = $m.Groups[1].Value }
    }
    foreach ($key in $Keys) {
        if (-not $refs.ContainsKey($key)) { throw "FAIL: no button '$key' in the snapshot" }
        Invoke-Tool 'act' @{ ref = $refs[$key]; action = 'invoke' } | Out-Null
    }

    $selector = "application[pid=`"$appPid`"] >> $Display"
    $deadline = (Get-Date).AddSeconds(3)
    while ($true) {
        $details = Invoke-Tool 'inspect' @{ selector = $selector }
        if ($details -match [regex]::Escape($Expect)) { break }
        if ((Get-Date) -gt $deadline) { throw "FAIL: the display does not show $Expect" }
        Start-Sleep -Milliseconds 250
    }
    Write-Host "PASS: $($Keys -join ' ') -> $Expect"
    exit 0
} catch {
    Write-Host $_
    exit 1
} finally {
    $stdin.Close()
    if (-not $proc.WaitForExit(10000)) { $proc.Kill() }
}
