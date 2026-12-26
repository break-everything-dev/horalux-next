# Check Horalux on a real Windows desktop: the clock window (styles, place,
# picture, click-through, stacking, "Show desktop"), how little it does while
# idle, start at login, and the settings window.
#
#   cargo build --release -p horalux -p horalux-gui
#   powershell -ExecutionPolicy Bypass -File scripts/verify-windows.ps1 [-Bin DIR] [-Out DIR]
#
# Prints PASS or FAIL for each check, saves screenshots to -Out, and exits
# with the number of failures. It uses its own settings and socket, so your
# clock and settings are left alone; it does move the mouse, open windows and
# show the desktop, so let it finish (about a minute).

param(
    [string]$Bin = "target\release",
    [string]$Out = "target\verify-windows"
)
$ErrorActionPreference = "Stop"
$Bin = (Resolve-Path $Bin).Path
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$horalux = Join-Path $Bin "horalux.exe"
$gui = Join-Path $Bin "horalux-gui.exe"

$work = Join-Path $env:TEMP "horalux-verify-$PID"
New-Item -ItemType Directory -Force $work | Out-Null
$env:HORALUX_RUNTIME_DIR = Join-Path $work "run"
$env:HORALUX_CONFIG = Join-Path $work "config.toml"
$env:XDG_DATA_HOME = Join-Path $work "data"
$env:XDG_STATE_HOME = Join-Path $work "state"
$env:XDG_CACHE_HOME = Join-Path $work "cache"
$env:NO_COLOR = "1"

Add-Type -ReferencedAssemblies System.Drawing, System.Windows.Forms @"
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

public static class Win {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
    [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr to, int x, int y, int w, int h, IntPtr from, int fx, int fy, uint op);

    public static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
    public static string Title(IntPtr h) { var s = new StringBuilder(256); GetWindowText(h, s, 256); return s.ToString(); }

    // Visible top-level windows, front to back.
    public static List<IntPtr> ZOrder() {
        var list = new List<IntPtr>();
        EnumWindows((h, l) => { if (IsWindowVisible(h)) list.Add(h); return true; }, IntPtr.Zero);
        return list;
    }

    public static Bitmap Shot(int x, int y, int w, int h) {
        var b = new Bitmap(w, h);
        // Not CopyFromScreen: it refuses to copy layered windows too.
        using (var g = Graphics.FromImage(b)) {
            IntPtr screen = GetDC(IntPtr.Zero), to = g.GetHdc();
            BitBlt(to, 0, 0, w, h, screen, x, y, 0x00CC0020 | 0x40000000); // SRCCOPY | CAPTUREBLT
            g.ReleaseHdc(to); ReleaseDC(IntPtr.Zero, screen);
        }
        return b;
    }

    // How many pixels differ clearly from colour c.
    public static int Different(Bitmap b, Color c) {
        int n = 0;
        for (int y = 0; y < b.Height; y++) for (int x = 0; x < b.Width; x++) {
            var p = b.GetPixel(x, y);
            if (Math.Abs(p.R - c.R) + Math.Abs(p.G - c.G) + Math.Abs(p.B - c.B) > 24) n++;
        }
        return n;
    }
}

// A plain window in a thread of its own, which counts the clicks it gets.
public class Backdrop : Form {
    public volatile int Clicks;
    public static Backdrop Open(string title, Color c, Rectangle r, bool border) {
        Backdrop b = null;
        var ready = new ManualResetEvent(false);
        var t = new Thread(() => {
            b = new Backdrop { Text = title, BackColor = c, StartPosition = FormStartPosition.Manual, Bounds = r };
            if (!border) b.FormBorderStyle = FormBorderStyle.None;
            b.MouseDown += (s, e) => b.Clicks++;
            b.Shown += (s, e) => { b.Bounds = r; b.Activate(); ready.Set(); };
            Application.Run(b);
        });
        t.SetApartmentState(ApartmentState.STA);
        t.IsBackground = true;
        t.Start();
        ready.WaitOne(10000);
        return b;
    }
    public void Do(string what) {
        Invoke((Action)(() => {
            if (what == "close") Close();
            if (what == "front") { TopMost = true; TopMost = false; Activate(); }
        }));
    }
}
"@
[Win]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

$script:failed = 0
function Check([string]$what, [bool]$ok, [string]$detail = "") {
    if ($ok) { Write-Host "PASS  $what" }
    else { $script:failed++; Write-Host "FAIL  $what   $detail" -ForegroundColor Red }
}
# `horalux ARGS`: its output; $LASTEXITCODE has the status.
function Horalux {
    # What a program says on stderr is no error for this script.
    $ErrorActionPreference = "Continue"
    & $horalux @args 2>&1 | ForEach-Object { "$_" } | Out-String
}
function Status { & $horalux --json status | Out-String | ConvertFrom-Json }
function Clock { [Win]::ZOrder() | Where-Object { [Win]::Class($_) -eq "Horalux" } | Select-Object -First 1 }
# The settings window of process $p. (Not MainWindowHandle, which can be a
# helper window.)
function Settings($p) {
    [Win]::ZOrder() | Where-Object {
        $owner = 0; [Win]::GetWindowThreadProcessId($_, [ref]$owner) | Out-Null
        $owner -eq $p.Id -and [Win]::Title($_) -eq "Horalux"
    } | Select-Object -First 1
}
# Close it as its X button does; whether the program ended.
function CloseSettings($p) {
    [Win]::PostMessage((Settings $p), 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    $p.WaitForExit(10000)
}
function RectOf($h) { $r = New-Object Win+RECT; [Win]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function Until([scriptblock]$cond, [double]$seconds = 5) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { if (& $cond) { return $true }; Start-Sleep -Milliseconds 100 }
    return [bool](& $cond)
}
function Place($h) { [Win]::ZOrder().IndexOf([IntPtr]$h) }
function Above($a, $b) { (Place $a) -ge 0 -and (Place $a) -lt (Place $b) }
function SaveScreen([string]$name) {
    $s = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $b = [Win]::Shot($s.X, $s.Y, $s.Width, $s.Height)
    $b.Save((Join-Path $Out "$name.png")); $b.Dispose()
}

$screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$grey = [System.Drawing.Color]::FromArgb(70, 90, 120)
Write-Host "screen $($screen.Width)x$($screen.Height), $((Get-CimInstance Win32_OperatingSystem).Caption)"

$daemon = $null
try {
    # ------------------------------------------------------------ start
    $said = Horalux start
    Check "start" ($LASTEXITCODE -eq 0 -and $said -match "Started the clock") $said
    $status = Status
    Check "status: shown by the windows backend" ($status.visible -and $status.backend -eq "windows") ($status | ConvertTo-Json -Compress)
    $daemon = Get-Process -Id $status.pid
    Check "no console window" ([Win]::Class($daemon.MainWindowHandle) -in "", "Horalux") ([Win]::Class($daemon.MainWindowHandle))
    Check "a second daemon gives way" ((Horalux daemon) -match "already running")

    # ------------------------------------------------------------ window
    $front = [Backdrop]::Open("Horalux backdrop", $grey, $screen, $true)
    Start-Sleep -Milliseconds 800
    Horalux position top-right --offset "40,60" | Out-Null
    Horalux set clock.seconds true | Out-Null
    Start-Sleep -Milliseconds 500
    $clock = Clock
    Check "there is a clock window" ($null -ne $clock)
    $ex = [Win]::GetWindowLong($clock, -20)
    Check "layered, transparent for the mouse, no activation, no taskbar button" (($ex -band 0x080800A0) -eq 0x080800A0) ("{0:x}" -f $ex)
    Check "topmost" (($ex -band 8) -ne 0) ("{0:x}" -f $ex)
    $r = RectOf $clock
    Check "in the top right corner" ($r.L -gt $screen.Width / 2 -and $r.R -le $screen.Width -and $r.T -ge 0 -and $r.T -le 120) "$($r.L),$($r.T) to $($r.R),$($r.B)"
    $shot = [Win]::Shot($r.L, $r.T, $r.R - $r.L, $r.B - $r.T)
    $drawn = [Win]::Different($shot, $grey)
    $shot.Save((Join-Path $Out "clock.png"))
    Check "the clock is drawn" ($drawn -gt 200) "$drawn pixels"
    SaveScreen "over-a-window"

    # ------------------------------------------------------ click-through
    $x = [int](($r.L + $r.R) / 2); $y = [int](($r.T + $r.B) / 2)
    $p = New-Object Win+POINT; $p.X = $x; $p.Y = $y
    Check "Windows finds the window below" ([Win]::WindowFromPoint($p) -eq $front.Handle) ([Win]::Class([Win]::WindowFromPoint($p)))
    [Win]::SetCursorPos($x, $y) | Out-Null
    [Win]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [Win]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Check "a click on the clock reaches the window below" (Until { $front.Clicks -ge 1 })
    Check "the clock did not take the focus" ([Win]::GetForegroundWindow() -ne $clock)

    # ------------------------------------------------------------ ticks
    $a = [Win]::Shot($r.L, $r.T, $r.R - $r.L, $r.B - $r.T); Start-Sleep -Milliseconds 2200
    $r2 = RectOf $clock
    $b = [Win]::Shot($r.L, $r.T, $r.R - $r.L, $r.B - $r.T)
    $changed = 0
    for ($i = 0; $i -lt $a.Width; $i++) { for ($j = 0; $j -lt $a.Height; $j++) { if ($a.GetPixel($i, $j) -ne $b.GetPixel($i, $j)) { $changed++ } } }
    Check "the seconds change" ($changed -gt 10) "$changed pixels"

    # ---------------------------------------------------- hide, show, fade
    Horalux hide | Out-Null
    Check "hidden" (Until { -not (Clock) })
    Horalux show | Out-Null
    Check "shown again" (Until { [bool](Clock) })
    $clock = Clock
    Horalux flash 1s | Out-Null

    # ------------------------------------------------------------ stacking
    $game = [Backdrop]::Open("Horalux full screen", [System.Drawing.Color]::DarkOliveGreen, $screen, $false)
    Check "above a full-screen window" (Until { Above (Clock) $game.Handle })
    SaveScreen "over-full-screen"
    Horalux set position.over_fullscreen false | Out-Null
    Check "over_fullscreen = false: behind the full-screen window" (Until { Above $game.Handle (Clock) })
    $front.Do("front")
    Check "above windows again when another window comes to the front" (Until { Above (Clock) $front.Handle })
    $game.Do("front")
    Check "and behind the full-screen window when that comes back" (Until { Above $game.Handle (Clock) })
    $game.Do("close")
    Check "above windows once it is closed" (Until { Above (Clock) $front.Handle })
    Horalux reset position.over_fullscreen | Out-Null

    Horalux set position.layer desktop | Out-Null
    Check "layer = desktop: below windows" (Until { Above $front.Handle (Clock) })
    Check "and not topmost" (([Win]::GetWindowLong((Clock), -20) -band 8) -eq 0)
    $desktop = [Win]::ZOrder() | Where-Object { [Win]::Class($_) -in "Progman", "WorkerW" } | Select-Object -Last 1
    if ($desktop) {
        Check "above the desktop" (Above (Clock) $desktop)
        $shell = New-Object -ComObject Shell.Application
        $shell.ToggleDesktop(); Start-Sleep -Seconds 2
        $order = ([Win]::ZOrder() | ForEach-Object { [Win]::Class($_) }) -join " "
        $r = RectOf (Clock)
        $p.X = $r.L + 2; $p.Y = $r.T + 2
        Check "Show desktop: still above the desktop" (Until { Above (Clock) $desktop }) $order
        SaveScreen "show-desktop"
        $shell.ToggleDesktop(); Start-Sleep -Seconds 2
        $front.Do("front")
        Check "and below windows afterwards" (Until { Above $front.Handle (Clock) })
    } else { Write-Host "SKIP  Show desktop (no desktop shell runs here)" }
    Horalux reset position.layer | Out-Null
    Check "layer = above again" (Until { Above (Clock) $front.Handle })

    # ------------------------------------------------------------ styles
    foreach ($s in "glass", "nixie", "terminal") {
        Horalux style set $s | Out-Null; Start-Sleep -Milliseconds 700
        $r = RectOf (Clock)
        $shot = [Win]::Shot($r.L, $r.T, $r.R - $r.L, $r.B - $r.T); $shot.Save((Join-Path $Out "style-$s.png"))
    }
    Horalux reset appearance.style | Out-Null
    Horalux set clock.locale ja_JP | Out-Null; Horalux set clock.date long | Out-Null; Start-Sleep -Milliseconds 700
    $r = RectOf (Clock)
    $shot = [Win]::Shot($r.L, $r.T, $r.R - $r.L, $r.B - $r.T); $shot.Save((Join-Path $Out "japanese.png"))
    Horalux reset clock.locale | Out-Null; Horalux reset clock.date | Out-Null

    # ------------------------------------------------------------ idle
    Horalux set clock.seconds false | Out-Null
    Horalux hide | Out-Null
    Start-Sleep -Seconds 2
    $daemon.Refresh(); $cpu = $daemon.TotalProcessorTime
    Start-Sleep -Seconds 5
    $daemon.Refresh(); $used = ($daemon.TotalProcessorTime - $cpu).TotalMilliseconds
    Check "hidden: no processor time in 5 s" ($used -eq 0) "$used ms"
    Horalux show | Out-Null
    $daemon.Refresh()
    $mb = [math]::Round($daemon.WorkingSet64 / 1MB, 1); $private = [math]::Round($daemon.PrivateMemorySize64 / 1MB, 1)
    Write-Host "INFO  memory: $mb MB working set, $private MB private; $($daemon.Threads.Count) threads, $($daemon.HandleCount) handles"

    # ------------------------------------------------------------ commands
    $doctor = Horalux doctor
    Check "doctor finds nothing broken" ($LASTEXITCODE -eq 0) $doctor
    Write-Host $doctor
    Write-Host (Horalux outputs)
    Check "fonts are found" ((Horalux font list) -match "Segoe UI")

    # ------------------------------------------------------------ start at login
    $run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
    $before = (Get-ItemProperty $run -ErrorAction SilentlyContinue).Horalux
    if ($null -eq $before) {
        Horalux autostart enable --no-start --force | Out-Null
        $entry = (Get-ItemProperty $run).Horalux
        Check "start at login is entered" ($entry -eq "`"$gui`" --start-clock") $entry
        Check "and reported" ((Horalux autostart status) -match "Autostart: on")
        Horalux stop | Out-Null
        Check "stopped" (Until { $daemon.HasExited })
        Check "no window is left" (Until { -not (Clock) })
        # What Windows does at login.
        Start-Process $gui -ArgumentList "--start-clock"
        Check "the login entry starts the clock" (Until { (Status).running } 10)
        $daemon = Get-Process -Id (Status).pid
        Horalux autostart disable | Out-Null
        Check "start at login is removed" ($null -eq (Get-ItemProperty $run).Horalux)
    } else { Write-Host "SKIP  start at login (yours is on)" }

    # ------------------------------------------------------------ settings window
    $window = Start-Process $gui -PassThru -ArgumentList "--theme", "dark"
    Check "the settings window opens" (Until { [bool](Settings $window) } 30)
    Start-Sleep -Seconds 4
    SaveScreen "settings"
    Check "it runs" (-not $window.HasExited)
    $area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    # Its borders are invisible and may reach 8 pixels further.
    $r = RectOf (Settings $window)
    Check "all of it is on the screen" ($r.L -ge $area.Left - 8 -and $r.T -ge $area.Top -and $r.R -le $area.Right + 8 -and $r.B -le $area.Bottom + 8) "$($r.L),$($r.T) to $($r.R),$($r.B) in $area"
    $second = Start-Process $gui -PassThru
    Check "a second one gives way to it" ($second.WaitForExit(10000))
    Check "which is in front now" (Until { [Win]::GetForegroundWindow() -eq (Settings $window) }) ([Win]::Title([Win]::GetForegroundWindow()))
    Check "it closes" (CloseSettings $window)
    foreach ($page in "style", "position", "behaviour", "system") {
        $window = Start-Process $gui -PassThru -ArgumentList "--page", $page, "--theme", $(if ($page -eq "position") { "light" } else { "dark" })
        Until { [bool](Settings $window) } 30 | Out-Null
        Start-Sleep -Seconds 4
        SaveScreen "settings-$page"
        Check "the $page page opens and closes" (CloseSettings $window)
    }
    $window = Start-Process $gui -PassThru -ArgumentList "--software-rendering"
    Check "it opens with software rendering" (Until { [bool](Settings $window) } 30)
    Start-Sleep -Seconds 2
    Check "and closes" (CloseSettings $window)
    Check "the clock still runs" ((Status).running)

    # ------------------------------------------------------------ stop
    $said = Horalux stop
    Check "stop" ($LASTEXITCODE -eq 0 -and (Until { $daemon.HasExited })) $said
    Check "it stopped normally" ((Get-Content (Join-Path $env:XDG_STATE_HOME "horalux\daemon.log") | Select-Object -Last 1) -match "stopped \(status 0\)")
} finally {
    if ($daemon -and -not $daemon.HasExited) { $daemon.Kill() }
    $log = Join-Path $env:XDG_STATE_HOME "horalux\daemon.log"
    if (Test-Path $log) { Write-Host "---- daemon.log"; Get-Content $log | Write-Host }
    Start-Sleep -Milliseconds 300
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
Write-Host "$script:failed failed; screenshots in $Out"
exit $script:failed
