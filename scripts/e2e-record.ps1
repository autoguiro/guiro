<#
.SYNOPSIS
Acceptance for batch 26: `guiro record` on Windows keeps 10 fps for a minute,
draws every click where it was made (within 4 px) and never shows a password.

.DESCRIPTION
Targets (all by default; names after -Targets):

  calculator  the Calculator, `record --app CalculatorApp`, clicks 1 7 + 2 3 =.
  notepad     Notepad, `record --app Notepad`: a file opened in a new tab of
              the running window (the window may be in use: it is left as
              it was found), text typed, ctrl+s, clicks in the text.
  winforms    tests/apps/winforms-sample.ps1 -Password, a window with no DPI
              support under Windows PowerShell 5.1 (on a scaled screen the
              "window without DPI support" case): clicks, typed text and a
              password; the secret must not reach the marks journal.
  qt          the Qt 5 test application with the probe (-QtApp, -ProbeDir),
              `record --app guiro_qt5_testapp`, clicks by centre.

For each click the script decodes the recording's frame (`guiro frame`) just
before and just after it and finds the pixels that turned red: their centre
must be within 4 px of the click point, scaled the way the recording is.
Exit 1 on any failure. Needs Windows PowerShell 5.1 or 7 and the video codec
(`guiro fetch video` once). Drives the desktop for `-Seconds` per target:
leave the mouse and keyboard alone.

.EXAMPLE
$env:GUIRO = "$PWD\target\release\guiro.exe"; scripts\e2e-record.ps1
1..3 | ForEach-Object { scripts\e2e-record.ps1 -Quiet; if ($LASTEXITCODE) { break } }
scripts\e2e-record.ps1 -Targets winforms -Seconds 20
#>
param(
    [string]$Guiro = $(if ($env:GUIRO) { $env:GUIRO } else { 'guiro' }),
    [string]$Out = (Join-Path ([IO.Path]::GetTempPath()) 'guiro-e2e-record'),
    [int]$Seconds = 60,
    [string[]]$Targets = @('calculator', 'notepad', 'winforms', 'qt'),
    [string]$QtApp = $env:GUIRO_QT5_TESTAPP,
    [string]$ProbeDir = $env:GUIRO_PROBE_DIR,
    [switch]$Quiet
)
$ErrorActionPreference = 'Continue'
# `powershell -File … -Targets a,b` passes one string.
$Targets = @($Targets | ForEach-Object { $_ -split ',' })
New-Item -ItemType Directory -Force $Out | Out-Null
$Guiro = (Get-Command $Guiro).Source
$script:failed = 0
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path

# Windows PowerShell 5.1 drops a `"` inside an argument to a native program
# unless it is written `\"` (PowerShell 7.3+ passes it as it is).
$OldQuoting = $PSVersionTable.PSVersion -lt [version]'7.3'
function Q([string]$arg) { if ($OldQuoting) { $arg -replace '"', '\"' } else { $arg } }
function Step([string]$text) { Write-Host "`n== $text" }
function Say([string]$text) { if (-not $Quiet -or $text -like 'FAILED*') { Write-Host "   $text" } }
function Fail([string]$text) { Say "FAILED: $text"; $script:failed = 1 }
function Now-Ms { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }

# The checks need physical pixels from the Win32 calls too.
Add-Type -ReferencedAssemblies System.Drawing @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;

public static class E2e {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attribute, out RECT rect, int size);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }

    static E2e() { SetProcessDpiAwarenessContext(new IntPtr(-4)); }

    // "hwnd|title" of every visible top-level window with a title.
    public static string[] Windows() {
        var found = new List<string>();
        EnumWindows((h, l) => {
            if (IsWindowVisible(h)) {
                var title = new StringBuilder(256);
                GetWindowText(h, title, 256);
                if (title.Length > 0) found.Add(h.ToInt64() + "|" + title);
            }
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }

    // The window's visible frame on the screen: x y w h.
    public static int[] Frame(long hwnd) {
        RECT r;
        if (DwmGetWindowAttribute(new IntPtr(hwnd), 9, out r, 16) != 0) return null;
        return new[] { r.Left, r.Top, r.Right - r.Left, r.Bottom - r.Top };
    }

    static byte[] Pixels(string path, out int width, out int height) {
        using (var bmp = new Bitmap(path)) {
            width = bmp.Width; height = bmp.Height;
            var data = bmp.LockBits(new Rectangle(0, 0, width, height), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            var bytes = new byte[data.Stride * height];
            Marshal.Copy(data.Scan0, bytes, 0, bytes.Length);
            bmp.UnlockBits(data);
            return bytes;
        }
    }

    // The pixels near x,y that are red in `after` and were not in `before`:
    // "count centreX centreY width height".
    public static string Reddened(string before, string after, int x, int y, int half) {
        int w, h, w2, h2;
        var old = Pixels(before, out w, out h);
        var now = Pixels(after, out w2, out h2);
        if (w != w2 || h != h2) return "0 0 0 " + w2 + " " + h2;
        int count = 0; double sx = 0, sy = 0;
        for (int row = Math.Max(y - half, 0); row < Math.Min(y + half, h); row++) {
            for (int col = Math.Max(x - half, 0); col < Math.Min(x + half, w); col++) {
                int i = (row * w + col) * 4;                      // BGRA
                int red = now[i + 2] - now[i + 1];
                int was = old[i + 2] - old[i + 1];
                if (red > 30 && red - was > 40) { count++; sx += col; sy += row; }
            }
        }
        if (count == 0) return "0 0 0 " + w + " " + h;
        return count + " " + (sx / count).ToString("F1", System.Globalization.CultureInfo.InvariantCulture) + " "
            + (sy / count).ToString("F1", System.Globalization.CultureInfo.InvariantCulture) + " " + w + " " + h;
    }

    // Pixels of the colour of the keys plaque (#0A84FF at alpha 0.6 over
    // anything) in the lower fifth of the picture. The alpha keeps the colour's
    // distance between the channels over any grey, a dark status bar as well.
    public static int Plaque(string path) {
        int w, h;
        var px = Pixels(path, out w, out h);
        int count = 0;
        for (int row = h * 4 / 5; row < h; row++)
            for (int col = 0; col < w; col++) {
                int i = (row * w + col) * 4;
                int green = px[i] - px[i + 1], red = px[i] - px[i + 2];
                if (green > 50 && green < 100 && red > 120 && red < 175) count++;
            }
        return count;
    }
}
'@
[void][E2e]::Frame(0)

function Run-Guiro {
    $quoted = $args | ForEach-Object { Q "$_" }
    $output = & $Guiro @quoted 2>&1
    $script:code = $LASTEXITCODE
    return $output
}
function Find-Centre([string]$selector, [string[]]$more = @()) {
    $json = Run-Guiro find $selector --format json @more
    if ($script:code -ne 0) { return $null }
    $node = (($json -join "`n") | ConvertFrom-Json).nodes | Select-Object -First 1
    if (-not $node -or -not $node.bounds) { return $null }
    return @([int]($node.bounds.x + [math]::Floor($node.bounds.w / 2)), [int]($node.bounds.y + [math]::Floor($node.bounds.h / 2)))
}

# --- the recording in the background and the clicks made during it --------
$script:rec = $null
$script:clicks = @()
$script:T0 = 0
function Start-Record([string]$name, [string[]]$recordArgs) {
    $script:video = Join-Path $Out "$name.mp4"
    $script:summary = Join-Path $Out "$name.json"
    $script:errlog = Join-Path $Out "$name.err"
    Remove-Item $script:video, $script:summary, $script:errlog -ErrorAction SilentlyContinue
    $argList = @('record') + $recordArgs + @('-o', "`"$($script:video)`"", '--duration', "$Seconds", '--format', 'json')
    $script:rec = Start-Process -FilePath $Guiro -ArgumentList ($argList -join ' ') -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $script:summary -RedirectStandardError $script:errlog
    $null = $script:rec.Handle
    $until = (Get-Date).AddSeconds(30)
    while (-not ((Test-Path $script:errlog) -and (Select-String -Path $script:errlog -Pattern 'recording ' -Quiet))) {
        if ($script:rec.HasExited -or (Get-Date) -gt $until) {
            Fail "record did not start: $(Get-Content $script:errlog -Raw)"
            return $false
        }
        Start-Sleep -Milliseconds 20
    }
    $script:T0 = Now-Ms
    $script:clicks = @()
    return $true
}
function At-Second([int]$second) {
    $left = $second * 1000 - ((Now-Ms) - $script:T0)
    if ($left -gt 0) { Start-Sleep -Milliseconds $left }
}
# Click on a selector (or, with -At, at a point) and note when and where.
function Click([string]$selector, [switch]$Probe) {
    $point = if ($Probe) { Find-Centre $selector @('--source', 'probe') } else { Find-Centre $selector }
    if (-not $point) { Fail "no element $selector"; return }
    $before = Now-Ms
    if ($Probe) { $null = Run-Guiro click --at "$($point[0]),$($point[1])" } else { $null = Run-Guiro click $selector }
    $after = Now-Ms
    if ($script:code -ne 0) { Fail "click $selector exit $($script:code)"; return }
    $script:clicks += , @(($before - $script:T0), ($after - $script:T0), $point[0], $point[1])
}
function Click-At([int]$x, [int]$y) {
    $before = Now-Ms
    $null = Run-Guiro click --at "$x,$y"
    $after = Now-Ms
    if ($script:code -ne 0) { Fail "click --at $x,$y exit $($script:code)"; return }
    $script:clicks += , @(($before - $script:T0), ($after - $script:T0), $x, $y)
}
function Frame-At([string]$path, [long]$at) {
    $null = Run-Guiro frame $script:video --at ([math]::Max($at, 0)) -o $path
    if ($script:code -ne 0) { Fail "frame at $at ms: exit $($script:code)"; return $false }
    return $true
}

# Waits for the recording and checks its rate and every click's mark against
# the window's place (WIN: x y w h of the picture's source on the screen).
function Finish([int[]]$win) {
    $script:rec.WaitForExit()
    if ($script:rec.ExitCode -ne 0) { Fail "record exited $($script:rec.ExitCode): $(Get-Content $script:errlog -Raw)"; return }
    $record = Get-Content $script:summary -Raw | ConvertFrom-Json
    $fps = $record.frames * 1000 / $record.duration_ms
    $size = (Get-Item $script:video).Length
    Say ("{0}x{1}, {2} frames in {3} ms = {4:N1} fps, {5} dropped, {6:N2} MB" -f $record.width, $record.height, $record.frames, $record.duration_ms, $fps, $record.dropped, ($size / 1MB))
    if ($fps -lt 9) { Fail ("{0:N1} fps, expected at least 9" -f $fps) }
    $scale = $record.width / $win[2]
    $tmp = Join-Path $Out 'frames'
    New-Item -ItemType Directory -Force $tmp | Out-Null
    $base = Join-Path $tmp 'base.png'
    $now = Join-Path $tmp 'at.png'
    foreach ($click in $script:clicks) {
        $x = [int][math]::Round(($click[2] - $win[0]) * $scale)
        $y = [int][math]::Round(($click[3] - $win[1]) * $scale)
        # The picture without the mark: after it is gone (it shows 600 ms), so
        # that what the click itself changes (a ticked box, a pressed key) is
        # in both frames; near the end of the video, before the click.
        $baseAt = $click[1] + 900
        if ($baseAt -gt $record.duration_ms - 200) { $baseAt = $click[0] - 300 }
        if (-not (Frame-At $base $baseAt)) { continue }
        $best = $null
        # The mark shows for 600 ms from the moment the input was sent,
        # somewhere between the start and the return of `guiro click`.
        foreach ($at in ($click[1] - 100), $click[1], ($click[1] + 100), ($click[1] + 200)) {
            if (-not (Frame-At $now $at)) { continue }
            $found = ([E2e]::Reddened($base, $now, $x, $y, 90) -split ' ')
            if (-not $best -or [int]$found[0] -gt [int]$best[0]) { $best = $found }
        }
        $count = [int]$best[0]
        # The circle has a radius of 28 picture pixels (D22).
        if ($count -lt 800 * [math]::Min(1, $scale * $scale) / 2) {
            Fail "click at $x,$y ($([math]::Round($click[1] / 1000, 1)) s): no mark near it ($count red pixels)"
            continue
        }
        $dx = [double]::Parse($best[1], [Globalization.CultureInfo]::InvariantCulture) - $x
        $dy = [double]::Parse($best[2], [Globalization.CultureInfo]::InvariantCulture) - $y
        $text = "click at $x,$y ($([math]::Round($click[1] / 1000, 1)) s): mark {0:+0.0;-0.0},{1:+0.0;-0.0} px off, $count px" -f $dx, $dy
        if ([math]::Abs($dx) -le 4 -and [math]::Abs($dy) -le 4) { Say "ok   $text" } else { Fail $text }
    }
}

# The window opened since START (a list from [E2e]::Windows) whose title matches.
function New-Window([string[]]$start, [string]$title, [int]$wait = 15) {
    $until = (Get-Date).AddSeconds($wait)
    while ((Get-Date) -lt $until) {
        foreach ($line in [E2e]::Windows()) {
            $hwnd, $name = $line -split '\|', 2
            if ($name -match $title -and $start -notcontains $line) { return [long]$hwnd }
        }
        Start-Sleep -Milliseconds 200
    }
    return 0
}
function Window-Of([string]$title) {
    foreach ($line in [E2e]::Windows()) {
        $hwnd, $name = $line -split '\|', 2
        if ($name -match $title) { return [long]$hwnd }
    }
    return 0
}

$stop = @()
function Stop-Started { foreach ($p in $script:stop) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }; $script:stop = @() }

function Do-Calculator {
    Step 'Calculator, record --app CalculatorApp'
    # A Calculator process without a window (the UWP app keeps one after its window is closed)
    # is not a running Calculator.
    $had = [bool](Window-Of '^Calculator$')
    if (-not $had) { Start-Process calc.exe; Start-Sleep -Seconds 3 }
    $app = 'application[name="CalculatorApp"]'
    $null = Run-Guiro wait "$app >> button[name=`"Seven`"]" --timeout 15000
    if ($script:code -ne 0) { Fail 'no Calculator'; return }
    $hwnd = Window-Of '^Calculator$'
    if (-not $hwnd) { Fail 'no Calculator window'; return }
    $win = [E2e]::Frame($hwnd)
    Say "window $($win -join ',')"
    if (-not (Start-Record 'calculator' @('--app', 'CalculatorApp'))) { return }
    $keys = 'One', 'Seven', 'Plus', 'Two', 'Three', 'Equals'
    $second = 3
    foreach ($key in $keys) { At-Second $second; Click "$app >> button[name=`"$key`"]"; $second += 3 }
    $second = $Seconds - 3 * $keys.Count - 3
    foreach ($key in $keys) { At-Second $second; Click "$app >> button[name=`"$key`"]"; $second += 3 }
    Finish $win
    $null = Run-Guiro click "$app >> button[name=`"Clear`"]"
    if (-not $had) { Get-Process CalculatorApp -ErrorAction SilentlyContinue | Stop-Process -Force }
}

function Do-Notepad {
    Step 'Notepad, record --app Notepad'
    $file = Join-Path $Out 'e2e-record.txt'
    Set-Content -Path $file -Value '' -Encoding ascii
    $had = Window-Of 'Notepad$'
    $start = [E2e]::Windows()
    Start-Process notepad.exe -ArgumentList "`"$file`""
    $hwnd = 0
    $until = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $until -and -not $hwnd) {
        $hwnd = Window-Of '^e2e-record\.txt - Notepad$'
        Start-Sleep -Milliseconds 200
    }
    if (-not $hwnd) { Fail 'no Notepad window with the file'; return }
    $doc = 'application[name="Notepad"] >> document'
    $null = Run-Guiro do focus $doc
    $win = [E2e]::Frame($hwnd)
    Say "window $($win -join ',') ($(if ($had) { 'a tab in the running Notepad' } else { 'a new window' }))"
    if (-not (Start-Record 'notepad' @('--app', 'Notepad'))) { return }
    $point = Find-Centre $doc
    At-Second 3; Click-At ($point[0] - 300) ($point[1] - 200)
    At-Second 6; $null = Run-Guiro type 'Hello, guiro 123' --into $doc
    $typedAt = (Now-Ms) - $script:T0
    At-Second 10; $null = Run-Guiro key ctrl+s
    At-Second 14; Click-At ($point[0] + 300) ($point[1] + 200)
    At-Second ($Seconds - 3); Click-At ($point[0]) ($point[1])
    $typed = (Now-Ms) - $script:T0
    Finish $win
    # The plaque with the typed text is in the frames after typing and saving.
    $plaque = Join-Path $Out 'notepad-keys.png'
    $n = 0
    foreach ($after in 100, 300, 600, 900) {
        if (Frame-At $plaque ($typedAt + $after)) { $n = [math]::Max($n, [E2e]::Plaque($plaque)) }
    }
    if ($n -lt 40) { Fail "no keys plaque in the frames after typing ($n blue pixels)" } else { Say "keys plaque after typing: $n blue pixels" }
    # Leave the window as found: close the tab this script opened (saved, no prompt).
    $null = Run-Guiro do focus $doc
    $null = Run-Guiro key ctrl+w
    if ($had) { Start-Sleep -Milliseconds 500 } else { Get-Process notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -eq $hwnd } | Stop-Process -Force }
}

function Do-Winforms {
    Step 'WinForms sample (no DPI support) with a password'
    $secret = 'sw0rdf1sh-record'
    $sample = Join-Path $Here '..\tests\apps\winforms-sample.ps1'
    $p = Start-Process powershell -ArgumentList '-NoProfile', '-File', "`"$sample`"", '-Password', '-Title', 'guiro-e2e-record' -PassThru
    $script:stop += $p
    $app = "application[pid=`"$($p.Id)`"]"
    $null = Run-Guiro wait "$app >> *[name=`"password`"]" --timeout 20000
    if ($script:code -ne 0) { Fail 'no WinForms sample'; return }
    Start-Sleep -Seconds 1
    $hwnd = Window-Of '^guiro-e2e-record$'
    $win = [E2e]::Frame($hwnd)
    Say "window $($win -join ',')"
    $journal = Join-Path $env:LOCALAPPDATA 'guiro\run\marks.jsonl'
    if (-not (Start-Record 'winforms' @('--app', "$($p.Id)"))) { return }
    At-Second 3; Click "$app >> button[name=`"Press`"]"
    At-Second 6; Click "$app >> *[name=`"display`"]"
    At-Second 9; $null = Run-Guiro type 'hello 7' --into "$app >> *[name=`"display`"]"
    At-Second 14; $null = Run-Guiro type $secret --into "$app >> *[name=`"password`"]"
    $typed = (Now-Ms) - $script:T0 + 500
    Start-Sleep -Milliseconds 300
    Copy-Item $journal (Join-Path $Out 'marks.jsonl') -ErrorAction SilentlyContinue
    $marks = Join-Path $Out 'marks.jsonl'
    if (-not (Test-Path $marks)) { Fail 'no marks journal while recording' }
    elseif (Select-String -Path $marks -Pattern $secret -SimpleMatch -Quiet) { Fail 'the password is in the marks journal' }
    elseif (-not (Select-String -Path $marks -Pattern '•' -SimpleMatch -Quiet)) { Fail 'the journal holds no masked text for the password' }
    else { Say 'password: masked in the marks journal' }
    At-Second ($Seconds - 6); Click "$app >> button[name=`"Press`"]"
    Finish $win
    $shot = Join-Path $Out 'password.png'
    if (Frame-At $shot $typed) { Say "look at $shot`: the field and the plaque show bullets" }
    Stop-Started
}

function Do-Qt {
    Step 'Qt 5 test application with the probe, record --app guiro_qt5_testapp'
    if (-not $QtApp -or -not (Test-Path $QtApp)) { Fail 'no Qt test application: -QtApp or $env:GUIRO_QT5_TESTAPP (probes\qt5\testapp\build.ps1)'; return }
    if ($ProbeDir) { $env:GUIRO_PROBE_DIR = $ProbeDir }
    $launched = Run-Guiro launch '--' $QtApp
    if ($script:code -ne 0) { Fail "launch failed: $($launched -join ' ')"; return }
    $pid2 = (Get-Process guiro_qt5_testapp -ErrorAction SilentlyContinue | Select-Object -First 1).Id
    $script:stop += (Get-Process -Id $pid2)
    # The tree for clicks comes from UIA (Qt's own bridge, with screen
    # positions); the probe `launch` loaded answers for the same widgets.
    $app = 'application[name="guiro_qt5_testapp"]'
    $probed = 'application[name="guiro-qt5-testapp"]'
    $null = Run-Guiro wait "$probed >> button[name=`"Greet`"]" --source probe --timeout 20000
    if ($script:code -ne 0) { Fail 'no Qt window through the probe'; return }
    $null = Run-Guiro wait "$app >> button[name=`"Greet`"]" --timeout 20000
    if ($script:code -ne 0) { Fail 'no Qt window through UIA'; return }
    Start-Sleep -Seconds 1
    $hwnd = Window-Of '^guiro Qt5 widgets$'
    $win = [E2e]::Frame($hwnd)
    Say "window $($win -join ',')"
    if (-not (Start-Record 'qt' @('--app', 'guiro_qt5_testapp'))) { return }
    $second = 3
    foreach ($name in 'Greet', 'Remember') { At-Second $second; Click "$app >> *[name=`"$name`"]"; $second += 3 }
    # The probe's own action (in process): look at the frame it leaves; the
    # probe gives no screen position, so nothing is measured.
    At-Second 12; $null = Run-Guiro do invoke "$probed >> button[name=`"Greet`"]" --source probe
    if ($script:code -ne 0) { Fail 'invoke through the probe failed' }
    $probeAt = (Now-Ms) - $script:T0
    At-Second 16; $null = Run-Guiro type 'Ada' --into "$app >> *[id=`"mainWindow.nameEdit`"]"
    At-Second ($Seconds - 6); Click "$app >> *[name=`"Remember`"]"
    Finish $win
    $shot = Join-Path $Out 'qt-probe-invoke.png'
    if (Frame-At $shot ($probeAt + 150)) { Say "look at $shot`: a frame around Greet from the probe's invoke" }
    Stop-Started
}

foreach ($target in $Targets) {
    switch ($target) {
        'calculator' { Do-Calculator }
        'notepad' { Do-Notepad }
        'winforms' { Do-Winforms }
        'qt' { Do-Qt }
        default { Fail "unknown target $target" }
    }
    Stop-Started
}

Step 'result'
if ($script:failed -eq 0) { Say "PASS ($Out)" } else { Say "FAIL ($Out)" }
exit $script:failed
