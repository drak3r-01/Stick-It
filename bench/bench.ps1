# Banc d'essai Windows : lance Stick-It sur des notes de démonstration, capture l'écran à chaque étape
# (repos, survol, édition, sélection, menu natif, gestionnaire) et mesure RAM / CPU / modules chargés.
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
  // Fenêtres visibles de haut en bas (ordre Z), avec style étendu et réponse à WM_NCHITTEST au point (x, y).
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
  [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr h, out int pid);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, int flags, int extra);
  // Win+D : « Afficher le bureau ».
  public static void WinD() { keybd_event(0x5B, 0, 0, 0); keybd_event(0x44, 0, 0, 0); keybd_event(0x44, 0, 2, 0); keybd_event(0x5B, 0, 2, 0); }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, int m, IntPtr w, IntPtr l);
  // Ferme les boîtes de dialogue visibles (classe #32770) et renvoie leurs titres.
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
New-Item -ItemType Directory -Force $Out | Out-Null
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
function Drag($x1, $y1, $x2, $y2) { Point $x1 $y1; Down; for ($k = 1; $k -le 10; $k++) { MoveTo ($x1 + ($x2 - $x1) * $k / 10) ($y1 + ($y2 - $y1) * $k / 10); Start-Sleep -Milliseconds 40 }; Up }
# L'image du runner ouvre parfois des boîtes de dialogue système (fichier d'échange) qui volent les clics.
function Clean() { $t = [M]::CloseDialogs(); if ($t) { Write-Host "Fermeture : $t"; Start-Sleep 1 } }
function Fg($step) { Write-Host "$step : sous le curseur = $([M]::Probe([System.Windows.Forms.Cursor]::Position.X, [System.Windows.Forms.Cursor]::Position.Y)), stick-it pid $($p.Id)"; $id = 0; [void][M]::GetWindowThreadProcessId([M]::GetForegroundWindow(), [ref]$id); Write-Host "$step : premier plan = $((Get-Process -Id $id -ErrorAction SilentlyContinue).ProcessName) ($id)" }
function DClick($x, $y) { Point $x $y; Down; [M]::mouse_event(4,0,0,0,0); Start-Sleep -Milliseconds 80; Down; Up }
# La note est-elle la fenêtre visible sous le point ? (vrai si la fenêtre sous le curseur appartient à Stick-It)
function NoteVisible($x, $y) { $o = [M]::Probe($x, $y); Write-Host "sous ($x,$y) : $o"; return ($o -like "*pid $($p.Id)") }
function Keys($k) { [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 300 }

$r = [ordered]@{ screen = "$($scr.Width)x$($scr.Height)"; os = [System.Environment]::OSVersion.VersionString; cpus = [Environment]::ProcessorCount; exe_bytes = (Get-Item $Exe).Length }
$dir = Join-Path $env:RUNNER_TEMP "notes"
Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
Copy-Item -Recurse bench\demo $dir
$env:STICKIT_DIR = $dir
Clean; (New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
Point 900 700
$env:STICKIT_PROFILE = "1"
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace.txt"
Start-Sleep 5
Shot "1-repos"

$p.Refresh()
$r.working_set_mb = [math]::Round($p.WorkingSet64 / 1MB, 1)
$r.private_mb = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
$r.threads = $p.Threads.Count; $r.handles = $p.HandleCount
$c0 = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 15; $p.Refresh(); $c1 = $p.TotalProcessorTime.TotalMilliseconds
$r.idle_cpu_ms_per_15s = [math]::Round($c1 - $c0, 1)
$mods = $p.Modules | ForEach-Object { $_.ModuleName.ToLower() } | Sort-Object -Unique
$mods | Out-File "$Out\modules.txt"
$r.modules_total = $mods.Count
$r.gpu_modules = @($mods | Where-Object { $_ -match "d3d|dxgi|opengl|vulkan|dcomp|d2d|nvapi|amdxc|igd|wgl|webview" })

# Survol du bandeau : boutons et infobulle.
Clean; Point 294 57; Fg "survol"; Start-Sleep -Milliseconds 900; Shot "2-survol"
# Édition : clic dans le texte, fin de ligne, saisie avec markdown.
Write-Host "Ordre Z :"; Write-Host ([M]::ZOrder(200, 237))
Clean; Click 200 237; Fg "clic"; Keys "{END} bio et **frais**"; Shot "3-edition"
# Sélection à la souris : barre de format contextuelle.
Clean; Drag 60 145 300 168; Shot "4-selection"
Keys "^b"; Shot "5-gras"
# Menu « ... » (menu natif Windows).
Clean; Click 323 57; Start-Sleep -Milliseconds 600; Shot "6-menu"; Keys "{ESC}"
# Clic droit : menu contextuel natif.
Clean; Click 200 300; Point 200 300; [M]::mouse_event(8,0,0,0,0); Start-Sleep -Milliseconds 60; [M]::mouse_event(16,0,0,0,0); Start-Sleep -Milliseconds 700; Shot "7-clic-droit"; Keys "{ESC}"
# Alt+↑ : déplacement de ligne (comme VS Code) ; double-clic sur le bandeau : renommer la note.
Clean; Click 200 237; Keys "%{UP}"; Shot "7a-alt-haut"
Clean; DClick 790 137; Start-Sleep -Milliseconds 400; Keys "Mon nom{ENTER}"; Shot "7b-renommer"

# Afficher le bureau (Win+D, geste à trois doigts) : les notes doivent rester visibles, devant le bureau, puis
# redescendre derrière les fenêtres quand elles reviennent. Un Bloc-notes agrandi sert de fenêtre à réduire.
$np = Start-Process notepad -PassThru -WindowStyle Maximized; Start-Sleep 3; Clean
$r.note_under_notepad = -not (NoteVisible 200 237)
Shot "9a-bloc-notes"
(New-Object -ComObject Shell.Application).ToggleDesktop(); Start-Sleep 3
$r.note_visible_after_toggledesktop = NoteVisible 200 237
Write-Host "Ordre Z après ToggleDesktop :"; Write-Host ([M]::ZOrder(200, 237)); Shot "9b-bureau-com"
(New-Object -ComObject Shell.Application).ToggleDesktop(); Start-Sleep 3
Shot "9c-restaure-com"
$r.note_hidden_after_restore = -not (NoteVisible 200 237)
[M]::WinD(); Start-Sleep 3
$r.note_visible_after_win_d = NoteVisible 200 237
Write-Host "Ordre Z après Win+D :"; Write-Host ([M]::ZOrder(200, 237)); Shot "9d-bureau-win-d"
[M]::WinD(); Start-Sleep 3
Shot "9e-restaure-win-d"
$r.note_hidden_after_restore_win_d = -not (NoteVisible 200 237)
Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue

# Seconde instance : réveille la première, qui affiche le gestionnaire.
Start-Process $Exe; Start-Sleep 3; Shot "8-gestionnaire"
$p.Refresh(); $r.working_set_after_mb = [math]::Round($p.WorkingSet64 / 1MB, 1); $r.peak_working_set_mb = [math]::Round($p.PeakWorkingSet64 / 1MB, 1)
$r.second_instance_exited = (@(Get-Process stick-it -ErrorAction SilentlyContinue).Count -eq 1)
Stop-Process -Id $p.Id -Force
Get-ChildItem $dir | Out-File "$Out\notes.txt"
Get-Content (Join-Path $dir "a.md") | Out-File "$Out\a.md"
$r | ConvertTo-Json -Depth 5 | Out-File "$Out\results.json" -Encoding utf8
Get-Content "$Out\results.json"
