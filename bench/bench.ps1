# Windows bench: runs Stick-It on demonstration notes, takes a screenshot at each step (at rest, hover, editing,
# selection, menus, notes list), checks the order of the windows, and measures memory, processor time and modules.
param([string]$Out = "bench-out", [string]$Exe = "target\release\stick-it.exe")
$ErrorActionPreference = "Continue"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class M { [DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [StructLayout(LayoutKind.Sequential)] public struct P { public int X, Y; }
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, int f);
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rt, B; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  // Visible windows from top to bottom (Z order), with their extended style and their answer to WM_NCHITTEST at (x, y).
  public static string ZOrder(int x, int y) {
    var o = new System.Text.StringBuilder();
    EnumWindows((h, l) => {
      if (!IsWindowVisible(h)) return true;
      R r; GetWindowRect(h, out r);
      if (r.Rt - r.L < 50) return true;
      int pid; GetWindowThreadProcessId(h, out pid);
      var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
      long ex = (long)GetWindowLongPtr(h, -20);
      bool inside = x >= r.L && x < r.Rt && y >= r.T && y < r.B;
      string hit = inside ? (" hit=" + (long)SendMessage(h, 0x84, IntPtr.Zero, (IntPtr)((y << 16) | (x & 0xFFFF)))) : "";
      o.AppendFormat("  {0} pid {1} [{2},{3},{4},{5}] ex=0x{6:X}{7}\n", c, pid, r.L, r.T, r.Rt, r.B, ex, hit);
      return true;
    }, IntPtr.Zero);
    return o.ToString();
  }
  public static string Probe(int x, int y) {
    var h = GetAncestor(WindowFromPoint(new P { X = x, Y = y }), 2); int pid;
    GetWindowThreadProcessId(h, out pid);
    var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
    return c + " pid " + pid;
  }
  // Rectangle of the top-level window visible at (x, y).
  public static string TopAt(int x, int y) {
    var h = GetAncestor(WindowFromPoint(new P { X = x, Y = y }), 2); R r; GetWindowRect(h, out r);
    return r.L + "," + r.T + "," + r.Rt + "," + r.B;
  }
  [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr h, out int pid);
  [DllImport("user32.dll")] static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  // Moves and resizes the first visible window of a class (Notepad, away from the notes).
  public static bool MoveByClass(string cls, int x, int y, int w, int hh) {
    bool ok = false;
    EnumWindows((h, l) => {
      var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
      if (!ok && IsWindowVisible(h) && c.ToString() == cls) { ShowWindow(h, 9); ok = MoveWindow(h, x, y, w, hh, true); }
      return true;
    }, IntPtr.Zero);
    return ok;
  }
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
  // ShowWindow on the first visible window of a class (6: minimize, 3: maximize).
  public static bool ShowByClass(string cls, int cmd) {
    bool ok = false;
    EnumWindows((h, l) => {
      var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
      if (!ok && IsWindowVisible(h) && c.ToString() == cls) { ok = true; ShowWindow(h, cmd); }
      return true;
    }, IntPtr.Zero);
    return ok;
  }
  [StructLayout(LayoutKind.Sequential)] struct AI { public int Size, MinAnimate; }
  [DllImport("user32.dll")] static extern bool SystemParametersInfo(int a, int b, ref AI p, int c);
  // Animation of minimized and restored windows (often disabled on the virtual machine of the bench).
  public static bool MinAnimate(bool on) { var a = new AI { Size = 8, MinAnimate = on ? 1 : 0 }; return SystemParametersInfo(0x49, 8, ref a, 0); }
  [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")] static extern bool SetParameter(int a, int b, IntPtr p, int c);
  // A dragged window moves with the pointer, as on any computer: the virtual machine only shows its outline.
  public static bool DragFullWindows() { return SetParameter(0x25, 1, IntPtr.Zero, 0); }
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, int flags);
  // What Windows does to a window whose frame changes (theme, scale of the screen): its rank must not change.
  public static bool ChangeFrameAt(int x, int y) {
    return SetWindowPos(GetAncestor(WindowFromPoint(new P { X = x, Y = y }), 2), IntPtr.Zero, 0, 0, 0, 0, 0x37);
  }
  // Client area, on the screen, of the main window of a process (visible, not a tool window): the notes list.
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out R r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref P p);
  public static string MainClientArea(int pid) {
    string res = "";
    EnumWindows((h, l) => {
      int wp; GetWindowThreadProcessId(h, out wp);
      if (res != "" || wp != pid || !IsWindowVisible(h) || ((long)GetWindowLongPtr(h, -20) & 0x80) != 0) return true;
      R r; GetClientRect(h, out r); P o = new P(); ClientToScreen(h, ref o);
      if (r.Rt > 250 && r.B > 300) res = o.X + "," + o.Y + "," + (o.X + r.Rt) + "," + (o.Y + r.B);
      return true;
    }, IntPtr.Zero);
    return res;
  }
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, int flags, int extra);
  // Win+D: "Show desktop".
  public static void WinD() { keybd_event(0x5B, 0, 0, 0); keybd_event(0x44, 0, 0, 0); keybd_event(0x44, 0, 2, 0); keybd_event(0x5B, 0, 2, 0); }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  // Rectangle of the topmost visible window of the process that has this class.
  public static string RectByClass(int pid, string cls) {
    string res = "";
    EnumWindows((h, l) => {
      int wp; GetWindowThreadProcessId(h, out wp);
      var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
      if (res != "" || wp != pid || !IsWindowVisible(h) || c.ToString() != cls) return true;
      R r; GetWindowRect(h, out r); res = r.L + "," + r.T + "," + r.Rt + "," + r.B;
      return true;
    }, IntPtr.Zero);
    return res;
  }
  // What Windows sends when it shuts down, to the invisible owner of the notes.
  public static bool EndSession(int pid) {
    bool ok = false;
    EnumWindows((h, l) => {
      int wp; GetWindowThreadProcessId(h, out wp);
      var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
      if (wp == pid && c.ToString().ToLower() == "static") { ok = SendMessage(h, 0x11, IntPtr.Zero, IntPtr.Zero) != IntPtr.Zero; SendMessage(h, 0x16, (IntPtr)1, IntPtr.Zero); }
      return true;
    }, IntPtr.Zero);
    return ok;
  }
  // Closes the visible dialog boxes (class #32770) and returns their titles.
  public static string CloseDialogs() {
    var r = new System.Text.StringBuilder();
    EnumWindows((h, l) => {
      if (!IsWindowVisible(h)) return true;
      var c = new System.Text.StringBuilder(64); GetClassName(h, c, 64);
      if (c.ToString() != "#32770") return true;
      var t = new System.Text.StringBuilder(256); GetWindowText(h, t, 256);
      r.Append(t).Append("; "); PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero); return true;
    }, IntPtr.Zero);
    return r.ToString();
  } }
"@
[void][M]::SetProcessDPIAware()
[void][M]::DragFullWindows()
# Taskbar buttons (UI Automation): the notes must not have one, only the notes list does while it is open. Notepad is
# the control sample: the detector must see it.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
function TaskbarButtons {
  try {
    $ae = [System.Windows.Automation.AutomationElement]
    $tray = $ae::RootElement.FindFirst("Children", (New-Object System.Windows.Automation.PropertyCondition($ae::ClassNameProperty, "Shell_TrayWnd")))
    $btn = New-Object System.Windows.Automation.PropertyCondition($ae::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    return @($tray.FindAll("Descendants", $btn) | ForEach-Object { $_.Current.Name })
  } catch { return @("error: $_") }
}
function Taskbar($tag) {
  $t = TaskbarButtons
  $r["taskbar_${tag}"] = $t -join " | "
  $r["taskbar_${tag}_stickit"] = @($t | Where-Object { $_ -match "Stick" }).Count
  Write-Host "Taskbar ($tag): $($t -join ' | ')"
}
New-Item -ItemType Directory -Force $Out | Out-Null

# Quick captures of a part of the screen during an action (flicker, intermediate images): only the images that change
# are kept, then put together on a sheet with the time of each one. Captured with GDI (BitBlt).
Add-Type -TypeDefinition @"
using System; using System.Collections.Generic; using System.Diagnostics; using System.Runtime.InteropServices; using System.Threading;
public static class Burst {
  [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr h);
  [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr h, IntPtr dc);
  [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
  [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int w, int h);
  [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr o);
  [DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr d, int x, int y, int w, int h, IntPtr s, int sx, int sy, int rop);
  [DllImport("gdi32.dll")] static extern int GetDIBits(IntPtr dc, IntPtr bmp, uint start, uint lines, byte[] bits, ref BIH bi, uint usage);
  [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr o);
  [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
  [StructLayout(LayoutKind.Sequential)] struct BIH { public int Size, Width, Height; public short Planes, Bits; public int Compression, SizeImage, XPpm, YPpm, ClrUsed, ClrImportant; }
  public static readonly List<byte[]> Frames = new List<byte[]>();
  public static readonly List<double> Times = new List<double>();
  public static int Total, W, H;
  static Thread th;
  public static void Start(int x, int y, int w, int h, int ms) {
    Finish(); Frames.Clear(); Times.Clear(); Total = 0; W = w; H = h;
    th = new Thread(() => {
      IntPtr scr = GetDC(IntPtr.Zero), mem = CreateCompatibleDC(scr), bmp = CreateCompatibleBitmap(scr, w, h), old = SelectObject(mem, bmp);
      var bi = new BIH { Size = 40, Width = w, Height = -h, Planes = 1, Bits = 32 };
      var sw = Stopwatch.StartNew(); ulong last = 0;
      while (sw.ElapsedMilliseconds < ms) {
        BitBlt(mem, 0, 0, w, h, scr, x, y, 0x40CC0020);
        var px = new byte[w * h * 4];
        GetDIBits(mem, bmp, 0, (uint)h, px, ref bi, 0);
        Total++;
        ulong k = 1469598103934665603UL;
        for (int i = 0; i < px.Length; i += 12) { k ^= px[i] | (ulong)px[i + 1] << 8 | (ulong)px[i + 2] << 16; k *= 1099511628211UL; }
        if (k != last && Frames.Count < 36) { Frames.Add(px); Times.Add(sw.Elapsed.TotalMilliseconds); last = k; }
      }
      SelectObject(mem, old); DeleteObject(bmp); DeleteDC(mem); ReleaseDC(IntPtr.Zero, scr);
    });
    th.IsBackground = true; th.Priority = ThreadPriority.Highest; th.Start();
    Thread.Sleep(40);
  }
  public static void Finish() { if (th != null) th.Join(); th = null; }
}
"@
function BurstStart($x, $y, $w, $h, $ms = 900) { [Burst]::Start($x, $y, $w, $h, $ms) }
function BurstSave($name) {
  [Burst]::Finish()
  $n = [Burst]::Frames.Count; $w = [Burst]::W; $h = [Burst]::H
  $r["burst_$name"] = "$n distinct images / $([Burst]::Total) captures"
  Write-Host "Burst ${name}: $($r["burst_$name"])"
  if ($n -eq 0) { return }
  $cols = [Math]::Min($n, 6); $rows = [Math]::Ceiling($n / $cols)
  $sheet = New-Object System.Drawing.Bitmap ($cols * ($w + 6)), ($rows * ($h + 20))
  $g = [System.Drawing.Graphics]::FromImage($sheet); $g.Clear([System.Drawing.Color]::FromArgb(40, 0, 60))
  $font = New-Object System.Drawing.Font "Segoe UI", 9
  for ($i = 0; $i -lt $n; $i++) {
    $bmp = New-Object System.Drawing.Bitmap $w, $h, ([System.Drawing.Imaging.PixelFormat]::Format32bppRgb)
    $d = $bmp.LockBits((New-Object System.Drawing.Rectangle 0, 0, $w, $h), [System.Drawing.Imaging.ImageLockMode]::WriteOnly, $bmp.PixelFormat)
    [System.Runtime.InteropServices.Marshal]::Copy([Burst]::Frames[$i], 0, $d.Scan0, $w * $h * 4); $bmp.UnlockBits($d)
    $cx = ($i % $cols) * ($w + 6); $cy = [Math]::Floor($i / $cols) * ($h + 20)
    $g.DrawImage($bmp, $cx, $cy + 18, $w, $h)
    $g.DrawString(("#{0}  {1:0} ms" -f $i, [Burst]::Times[$i]), $font, [System.Drawing.Brushes]::White, $cx + 2, $cy + 1)
    $bmp.Dispose()
  }
  $sheet.Save("$Out\burst-$name.png", [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $sheet.Dispose()
}
$scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
function Shot($name) {
  Start-Sleep -Milliseconds 500
  $bmp = New-Object System.Drawing.Bitmap $scr.Width, $scr.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($scr.Location, [System.Drawing.Point]::Empty, $scr.Size)
  $bmp.Save("$Out\$name.png", [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
}
function MoveTo($x, $y) { [M]::mouse_event(0x8001, [int]($x * 65535 / ($scr.Width - 1)), [int]($y * 65535 / ($scr.Height - 1)), 0, 0) }
function Point($x, $y) { MoveTo $x $y; Start-Sleep -Milliseconds 300 }
function Down() { [M]::mouse_event(2,0,0,0,0); Start-Sleep -Milliseconds 60 }
function Up() { [M]::mouse_event(4,0,0,0,0); Start-Sleep -Milliseconds 300 }
function Click($x, $y) { Point $x $y; Down; Up }
function RightClick($x, $y) { Point $x $y; [M]::mouse_event(8,0,0,0,0); Start-Sleep -Milliseconds 60; [M]::mouse_event(16,0,0,0,0); Start-Sleep -Milliseconds 700 }
function DoubleClick($x, $y) { Point $x $y; Down; [M]::mouse_event(4,0,0,0,0); Start-Sleep -Milliseconds 80; Down; Up }
function Drag($x1, $y1, $x2, $y2) { Point $x1 $y1; Down; for ($k = 1; $k -le 10; $k++) { MoveTo ($x1 + ($x2 - $x1) * $k / 10) ($y1 + ($y2 - $y1) * $k / 10); Start-Sleep -Milliseconds 40 }; Up }
function Keys($k) { [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 300 }
# The image of the runner sometimes opens system dialog boxes (paging file) that steal the clicks.
function Clean() { $t = [M]::CloseDialogs(); if ($t) { Write-Host "Closed: $t"; Start-Sleep 1 } }
function Foreground($step) { Write-Host "${step}: under the pointer = $([M]::Probe([System.Windows.Forms.Cursor]::Position.X, [System.Windows.Forms.Cursor]::Position.Y)), stick-it pid $($p.Id)"; $id = 0; [void][M]::GetWindowThreadProcessId([M]::GetForegroundWindow(), [ref]$id); Write-Host "${step}: foreground = $((Get-Process -Id $id -ErrorAction SilentlyContinue).ProcessName) ($id)" }
# Is the note the window visible at this point? (true if the window under the pointer belongs to Stick-It)
function NoteVisible($x, $y) { $o = [M]::Probe($x, $y); Write-Host "at ($x,$y): $o"; return ($o -like "*pid $($p.Id)") }

$r = [ordered]@{ screen = "$($scr.Width)x$($scr.Height)"; os = [System.Environment]::OSVersion.VersionString; cpus = [Environment]::ProcessorCount; exe_bytes = (Get-Item $Exe).Length }
$dir = Join-Path $env:RUNNER_TEMP "notes"
$state = Join-Path $env:RUNNER_TEMP "state"
Remove-Item -Recurse -Force $dir, $state -ErrorAction SilentlyContinue
Copy-Item -Recurse bench\demo $dir
$env:STICKIT_DIR = $dir
$env:STICKIT_STATE_DIR = $state
Clean; (New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
Point 900 700
$env:STICKIT_PROFILE = "1"
BurstStart 380 60 340 340 3500
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace.txt"
Start-Sleep 5
BurstSave "start"
Shot "1-at-rest"

$p.Refresh()
$r.working_set_mb = [math]::Round($p.WorkingSet64 / 1MB, 1)
$r.private_mb = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
$r.threads = $p.Threads.Count; $r.handles = $p.HandleCount
$c0 = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 15; $p.Refresh(); $c1 = $p.TotalProcessorTime.TotalMilliseconds
$r.idle_cpu_ms_per_15s = [math]::Round($c1 - $c0, 1)
$mods = $p.Modules | ForEach-Object { $_.ModuleName.ToLower() } | Sort-Object -Unique
$mods | Out-File "$Out\modules.txt"
$r.modules_total = $mods.Count
Taskbar "start"
$r.gpu_modules = @($mods | Where-Object { $_ -match "d3d|dxgi|opengl|vulkan|dcomp|d2d|nvapi|amdxc|igd|wgl|webview" })

# ---------- One note ----------
# Buttons in the header of "Weekend errands" (40,40, 330 wide): tasks 235, format 264, new 293, more 322, hide 351.
Clean; Point 293 58; Foreground "hover"; Start-Sleep -Milliseconds 900; Shot "2-hover"
# Editing: click in the text, end of the line, typing with markdown.
Write-Host "Z order:"; Write-Host ([M]::ZOrder(200, 240))
Clean; Click 200 240; Foreground "click"; Keys "{END} and **fresh**"; Shot "3-editing"
# Selection with the mouse: format bar.
Clean; Drag 60 145 300 168; Shot "4-selection"
Keys "^b"; Shot "5-bold"
# Menu of the note, then a second time (its window is reused), then a click on the button of the open menu closes it.
Clean; Click 322 58; Start-Sleep -Milliseconds 600; Shot "6-menu"; Keys "{ESC}"
Clean; BurstStart 200 40 420 520; Click 322 58; Start-Sleep -Milliseconds 700; BurstSave "menu-second-time"
BurstStart 200 40 420 520; Click 322 58; Start-Sleep -Milliseconds 700; BurstSave "menu-button-again"; Shot "6b-menu-closed-by-its-button"; Keys "{ESC}"
Clean; Click 264 58; Start-Sleep -Milliseconds 600; Shot "6c-format-menu"; Keys "{ESC}"
# Right-click: whole menu. A click elsewhere closes it, and Escape too.
Clean; Click 200 300; RightClick 200 300; Shot "7a-right-click"; Taskbar "menu_open"
Click 900 700; Start-Sleep -Milliseconds 700; Shot "7b-menu-closed-by-click"
Clean; BurstStart 180 260 280 500; RightClick 200 300; BurstSave "right-click-second-time"; Keys "{ESC}"; Start-Sleep -Milliseconds 500; Shot "7c-menu-closed-by-escape"
# Alt+Up moves the line; a double-click on the header renames the note.
Clean; Click 200 240; Keys "%{UP}"; Shot "7d-line-moved"
Clean; DoubleClick 790 138; Start-Sleep -Milliseconds 400; Keys "My name{ENTER}"; Shot "7e-renamed"

# ---------- Order of the notes ----------
# The active note must be in front of the others. "Emojis" (400,400) is moved up over "Ideas" (400,80): it is active, so
# in front; a click on "Ideas" brings that one to the front, and so on. Two cases: no application window (desktop shown,
# notes on top) and with a visible Notepad (notes at the bottom).
function HeaderOfEmojis() { return [int]([M]::TopAt(550, 470) -split ",")[1] + 18 }
function DragEmojis($y) { Drag 520 (HeaderOfEmojis) 520 $y; Start-Sleep -Milliseconds 500 }
function TestOrder($tag) {
  # In front as soon as the button of the mouse is pressed, and while the note is dragged.
  & Clean; $start = HeaderOfEmojis; Point 520 $start; Down
  foreach ($k in 1..5) { MoveTo 520 ($start - 24 * $k); Start-Sleep -Milliseconds 60 }
  $r["order_${tag}_while_dragging"] = [M]::TopAt(550, 350); Shot "8-order-dragging-$tag"
  $r["order_${tag}_emojis_in_front_while_dragging"] = -not ($r["order_${tag}_while_dragging"] -like "400,80,*")
  Up; Start-Sleep -Milliseconds 500
  $r["order_${tag}_after_move"] = [M]::TopAt(550, 350)
  $r["order_${tag}_emojis_in_front_after_move"] = -not ($r["order_${tag}_after_move"] -like "400,80,*")
  # Another note changes: the active one stays in front of it.
  [void][M]::ChangeFrameAt(550, 95); Start-Sleep -Milliseconds 300
  $r["order_${tag}_emojis_in_front_after_change_of_ideas"] = -not ([M]::TopAt(550, 350) -like "400,80,*")
  & Clean; Point 550 95; Down; Start-Sleep -Milliseconds 100
  $r["order_${tag}_ideas_in_front_while_pressed"] = ([M]::TopAt(550, 350) -like "400,80,*"); Up
  & Clean; Click 550 95; Start-Sleep -Milliseconds 500; Shot "8a-order-ideas-$tag"
  $r["order_${tag}_after_click_ideas"] = [M]::TopAt(550, 350)
  $r["order_${tag}_ideas_in_front"] = ($r["order_${tag}_after_click_ideas"] -like "400,80,*")
  & Clean; Click 550 500; Start-Sleep -Milliseconds 500; Shot "8b-order-emojis-$tag"
  $r["order_${tag}_after_click_emojis"] = [M]::TopAt(550, 350)
  $r["order_${tag}_emojis_in_front"] = -not ($r["order_${tag}_after_click_emojis"] -like "400,80,*")
  & Clean; DragEmojis 418
}
TestOrder "desktop"
$np = Start-Process notepad -PassThru; Start-Sleep 3
$r.notepad_moved = [M]::MoveByClass("Notepad", 0, 500, 390, 200); Start-Sleep 2
TestOrder "application"
Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1

# Desktop shown, two notes that overlap: an application that opens without covering them (notes at the bottom), then is
# minimized (notes in front of the desktop), must not change their order. Tried with each of the two notes in front.
function TestSwitch($tag, $y, $ideas) {
  & Clean; DragEmojis 306
  & Clean; Click 550 $y; Start-Sleep -Milliseconds 500
  $np = Start-Process notepad -PassThru; Start-Sleep 2
  [void][M]::MoveByClass("Notepad", 0, 500, 390, 200); Start-Sleep 2
  $r["switch_${tag}_application"] = [M]::TopAt(550, 350)
  $r["switch_${tag}_application_ok"] = (($r["switch_${tag}_application"] -like "400,80,*") -eq $ideas)
  Shot "8c-switch-$tag"
  [void][M]::ShowByClass("Notepad", 6); Start-Sleep 2
  $r["switch_${tag}_desktop"] = [M]::TopAt(550, 350)
  $r["switch_${tag}_desktop_ok"] = (($r["switch_${tag}_desktop"] -like "400,80,*") -eq $ideas)
  Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1
  & Clean; DragEmojis 418
}
TestSwitch "ideas" 95 $true
TestSwitch "emojis" 500 $false

# ---------- Show the desktop ----------
# Win+D, three-finger swipe: the notes must stay visible, in front of the desktop, then go back under the windows when
# these come back. A maximized Notepad is the window to minimize, "Ideas" (not pinned, 400,80) is the note to look at.
function TestDesktop($tag) {
  $np = Start-Process notepad -PassThru -WindowStyle Maximized; Start-Sleep 3; Clean
  $r["${tag}_under_notepad"] = -not (NoteVisible 550 250)
  Shot "9a-$tag-notepad"
  # A click on the pinned note does not bring the others above the applications.
  Click 150 58; Start-Sleep -Milliseconds 500
  $r["${tag}_under_notepad_after_click_on_pinned"] = -not (NoteVisible 550 250)
  if ($tag -eq "watched") {
    Taskbar "notepad"
    # The maximized Notepad is minimized (with animation): the notes must appear behind it, without passing in front.
    $r.minimize_animation = [M]::MinAnimate($true)
    BurstStart 380 60 340 340 1200; [void][M]::ShowByClass("Notepad", 6); Start-Sleep -Milliseconds 1300; BurstSave "minimize"
    $r.visible_after_minimize = NoteVisible 550 250
    [void][M]::MinAnimate($false); [void][M]::ShowByClass("Notepad", 3); Start-Sleep 2; & Clean
  }
  (New-Object -ComObject Shell.Application).ToggleDesktop(); Start-Sleep 3
  $r["${tag}_visible_after_toggle_desktop"] = NoteVisible 550 250
  Write-Host "Z order after ToggleDesktop ($tag):"; Write-Host ([M]::ZOrder(550, 250)); Shot "9b-$tag-desktop"
  # The notes must go behind Notepad as soon as it is restored, without a visible delay.
  if ($tag -eq "watched") { BurstStart 380 60 340 340 1500 }
  (New-Object -ComObject Shell.Application).ToggleDesktop(); Start-Sleep 3
  if ($tag -eq "watched") { BurstSave "restore" }
  $r["${tag}_hidden_after_restore"] = -not (NoteVisible 550 250)
  Shot "9c-$tag-restored"
  if ($tag -eq "watched") { BurstStart 380 60 340 340 1200 }
  [M]::WinD(); Start-Sleep 3
  if ($tag -eq "watched") { BurstSave "win-d" }
  $r["${tag}_visible_after_win_d"] = NoteVisible 550 250
  if ($tag -eq "watched") { Taskbar "after_win_d" }
  Write-Host "Z order after Win+D ($tag):"; Write-Host ([M]::ZOrder(550, 250)); Shot "9d-$tag-desktop-win-d"
  [M]::WinD(); Start-Sleep 3
  $r["${tag}_hidden_after_restore_win_d"] = -not (NoteVisible 550 250)
  Shot "9e-$tag-restored-win-d"
  Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1
}
TestDesktop "watched"

# Windows that stay visible after Win+D (always on top, or without a Minimize button, like a video call or some laptop
# tools): the notes must come in front of the desktop anyway.
function TestStayingWindow($tag, $options) {
  $np = Start-Process notepad -PassThru -WindowStyle Maximized; Start-Sleep 3; & Clean
  $script = "Add-Type -A System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.StartPosition = 'Manual'; `$f.Location = '900,520'; `$f.Size = '300,180'; `$f.Text = 'Staying'; $options; [void]`$f.ShowDialog()"
  $other = Start-Process powershell -ArgumentList "-NoProfile", "-Command", $script -PassThru; Start-Sleep 4
  [M]::WinD(); Start-Sleep 3
  $r["staying_${tag}_stays_visible"] = ([M]::Probe(1050, 600) -like "*pid $($other.Id)")
  $r["staying_${tag}_note_visible"] = NoteVisible 550 250
  Write-Host "Z order with a staying window ($tag):"; Write-Host ([M]::ZOrder(550, 250)); Shot "9f-staying-$tag"
  [M]::WinD(); Start-Sleep 2
  Stop-Process -Id $other.Id -Force -ErrorAction SilentlyContinue; Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1
}
TestStayingWindow "topmost" "`$f.TopMost = `$true"
TestStayingWindow "without_minimize" "`$f.MinimizeBox = `$false"

# ---------- Changes made by another computer ----------
# A sync service changes "Ideas", adds a note, and leaves a conflicting copy of "Night": the notes must follow.
Clean; Click 200 240
$ideas = Join-Path $dir "b.md"
[System.IO.File]::WriteAllText($ideas, [System.IO.File]::ReadAllText($ideas).Replace("- Light", "- Light`n- From another computer"))
[System.IO.File]::WriteAllText((Join-Path $dir "note-1.md"), "---`ncolor: #DCC8FF`n---`nBorn on another computer")
$night = [System.IO.File]::ReadAllText((Join-Path $dir "c.md"))
[System.IO.File]::WriteAllText((Join-Path $dir "c (Ann's conflicted copy 2026-12-21).md"), $night + "`nLine of the copy")
Start-Sleep 5; Foreground "after sync"; Shot "10-changes-from-another-computer"
$r.sync_copy_moved_to_trash = Test-Path (Join-Path $dir ".trash\c (Ann's conflicted copy 2026-12-21).md")
$r.sync_new_note_shown = @(Get-ChildItem -Recurse -Filter layouts.txt $state | Get-Content | Where-Object { $_ -match "open note-1$" }).Count -eq 1

# ---------- Notes list ----------
# A second instance wakes up the first one, which shows its list.
Start-Process $Exe; Start-Sleep 3; Shot "11a-list"; Taskbar "list"
$area = [M]::MainClientArea($p.Id) -split ","
$r.list_client_area = $area -join ","
if ($area.Count -eq 4) {
  # First card: "Hide" button, then "Show".
  $x = [int]$area[0] + 169; $y = [int]$area[1] + 217
  Clean; Click $x $y; Start-Sleep 1; Shot "11b-list-note-hidden"
  BurstStart 0 0 700 500; Click $x $y; Start-Sleep -Milliseconds 900; BurstSave "list-show"; Shot "11c-list-note-shown"
  # Menu of a card, then the trash.
  RightClick ([int]$area[0] + 100) ([int]$area[1] + 160); Shot "11d-list-menu"; Keys "{ESC}"
  Click ([int]$area[0] + 405) ([int]$area[1] + 86); Start-Sleep 1; Shot "11e-trash"
  Keys "%{F4}"; Start-Sleep 1
}
# New note (Ctrl+N) from "Weekend errands", then hidden (Ctrl+W).
Clean; Click 200 240; BurstStart 40 40 420 480 1200; Keys "^n"; Start-Sleep -Milliseconds 900; BurstSave "new-note"; Shot "12-new-note"; Keys "^w"
$p.Refresh(); $r.working_set_after_mb = [math]::Round($p.WorkingSet64 / 1MB, 1); $r.peak_working_set_mb = [math]::Round($p.PeakWorkingSet64 / 1MB, 1)
$r.second_instance_exited = (@(Get-Process stick-it -ErrorAction SilentlyContinue).Count -eq 1)

# ---------- Mistakes and accidents ----------
# The menu of a note at the bottom of the screen stays above the taskbar ("Night", 740,120).
$work = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
Clean; Drag 790 138 790 ($work.Bottom - 60)
Click 850 ($work.Bottom - 30); RightClick 850 ($work.Bottom - 20)
$menu = [M]::RectByClass($p.Id, "StickIt.Popup") -split ","
$r.menu_rectangle = $menu -join ","; $r.menu_above_taskbar = ($menu.Count -eq 4 -and [int]$menu[3] -le $work.Bottom -and [int]$menu[1] -ge 0)
Shot "13a-menu-above-taskbar"
# Its last item moves the note to the trash; the message that appears brings it back.
Click ([int]$menu[0] + 80) ([int]$menu[3] - 24); Start-Sleep -Milliseconds 600; Shot "13b-moved-to-trash"
$r.trashed = (Test-Path (Join-Path $dir ".trash\c.md")) -and -not (Test-Path (Join-Path $dir "c.md"))
$message = [M]::RectByClass($p.Id, "StickIt.Popup") -split ","
$r.message_rectangle = $message -join ","
Click ([int]$message[2] - 30) ([int]$message[1] + 20); Start-Sleep 1; Shot "13c-undone"
$r.trash_undone = Test-Path (Join-Path $dir "c.md")
Drag 790 ($work.Bottom - 60) 790 138
# The folded corner resizes the note ("Ideas", 400,80, 300 x 300).
Clean; Click 550 95; $corner = [M]::TopAt(450, 95) -split ","
Point ([int]$corner[2] - 11) ([int]$corner[3] - 11); Start-Sleep -Milliseconds 400; Shot "13d-corner"
Drag ([int]$corner[2] - 11) ([int]$corner[3] - 11) ([int]$corner[2] + 29) ([int]$corner[3] + 29)
$after = [M]::TopAt(450, 95) -split ","
$r.corner_resizes = (([int]$after[2] - [int]$corner[2]) -ge 35 -and ([int]$after[3] - [int]$corner[3]) -ge 35)
# Keyboard in the list, then the trash emptied for good, which asks first.
Start-Process $Exe; Start-Sleep 2; Clean
$area = [M]::MainClientArea($p.Id) -split ","
if ($area.Count -eq 4) {
  Keys "{DOWN}"; Keys "{RIGHT}"; Shot "14a-list-keyboard"
  Click ([int]$area[0] + 405) ([int]$area[1] + 86); Start-Sleep 1
  Click ([int]$area[2] - 50) ([int]$area[3] - 20); Shot "14b-empty-trash"
  $r.trash_asks_first = @(Get-ChildItem (Join-Path $dir ".trash") -Filter *.md).Count -gt 0
  $r.trash_before = @(Get-ChildItem (Join-Path $dir ".trash") -Filter *.md).Count
  Click ([int]$area[2] - 100) ([int]$area[3] - 20); Start-Sleep 1; Shot "14c-trash-emptied"
  $r.trash_after = @(Get-ChildItem (Join-Path $dir ".trash") -Filter *.md).Count
  Click ([int]$area[0] + 340) ([int]$area[1] + 86); Start-Sleep -Milliseconds 500
}
# Dark theme.
$themes = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
Set-ItemProperty $themes AppsUseLightTheme 0 -ErrorAction SilentlyContinue
Start-Sleep 1
if ($area.Count -eq 4) { Keys "%{F4}" }
# Windows shuts down while something was just typed: it must be on the disk when the answer comes back.
Clean; Click 100 105; Keys "{END} last words"
$r.session_end_answered = [M]::EndSession($p.Id)
$r.saved_at_session_end = [System.IO.File]::ReadAllText((Join-Path $dir "a.md")).Contains("last words")
# The process is killed, and starts again in the dark theme: everything is where it was, and nothing else was written.
$layouts = { (Get-ChildItem -Recurse -Filter layouts.txt $state | Get-Content | Sort-Object) -join "`n" }
$before = & $layouts
Stop-Process -Id $p.Id -Force; Start-Sleep 1
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace-restart.txt"; Start-Sleep 4
Start-Process $Exe; Start-Sleep 2; Shot "15-dark-theme"; Keys "%{F4}"
$r.positions_kept = ((& $layouts) -eq $before)
$r.unexpected_files = @(Get-ChildItem -Recurse -Force -File $dir | Where-Object { $_.Extension -ne ".md" } | ForEach-Object Name) -join ","
Set-ItemProperty $themes AppsUseLightTheme 1 -ErrorAction SilentlyContinue
# Thousands of notes, and a very long one.
Stop-Process -Id $p.Id -Force; Start-Sleep 1
$many = Join-Path $env:RUNNER_TEMP "many"; New-Item -ItemType Directory -Force $many | Out-Null
$filler = "Some words to fill the note with ordinary text. " * 20
foreach ($i in 1..2000) { [System.IO.File]::WriteAllText("$many\note-$i.md", "---`ncolor: #BFE0FF`nopen: false`n---`n# Note $i`n`n- [x] one`n- [ ] two`n`n$filler") }
[System.IO.File]::WriteAllText("$many\note-0.md", "---`ncolor: #C6EFC0`n---`n" + ("- [ ] a line with **bold** text`n" * 20000))
$env:STICKIT_DIR = $many
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace-many.txt"; Start-Sleep 5
Start-Process $Exe; Start-Sleep 3; Shot "16-many-notes"
$p.Refresh(); $r.many_working_set_mb = [math]::Round($p.WorkingSet64 / 1MB, 1); $r.many_private_mb = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
$r.many_cpu_ms = [math]::Round($p.TotalProcessorTime.TotalMilliseconds)
$env:STICKIT_DIR = $dir

# Same desktop test without watching the desktop: shows what Stick-It adds.
Stop-Process -Id $p.Id -Force; Start-Sleep 2
$env:STICKIT_DESKTOP_WATCH = "0"
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace-unwatched.txt"; Start-Sleep 5
TestDesktop "unwatched"
Remove-Item Env:\STICKIT_DESKTOP_WATCH
Stop-Process -Id $p.Id -Force
Get-ChildItem -Recurse -Force $dir, $state | Out-File "$Out\files.txt"
Get-Content (Join-Path $dir "a.md") | Out-File "$Out\a.md"
Get-Content (Join-Path $dir "b.md") | Out-File "$Out\b.md"
$r | ConvertTo-Json -Depth 5 | Out-File "$Out\results.json" -Encoding utf8
Get-Content "$Out\results.json"
