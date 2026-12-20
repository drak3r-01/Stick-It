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
  // Rectangle de la fenêtre de plus haut niveau visible au point (x, y).
  public static string TopAt(int x, int y) {
    var h = GetAncestor(WindowFromPoint(new P { X = x, Y = y }), 2); R r; GetWindowRect(h, out r);
    return r.L + "," + r.T + "," + r.Rt + "," + r.B;
  }
  [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr h, out int pid);
  [DllImport("user32.dll")] static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  // Déplace et redimensionne la première fenêtre visible d'une classe donnée (le Bloc-notes, hors des notes).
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
  // ShowWindow sur la première fenêtre visible d'une classe donnée (6 : réduire, 3 : agrandir).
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
  // Animation de réduction / restauration des fenêtres (souvent coupée sur la VM du banc).
  public static bool MinAnimate(bool on) { var a = new AI { Size = 8, MinAnimate = on ? 1 : 0 }; return SystemParametersInfo(0x49, 8, ref a, 0); }
  // Rectangle de la fenêtre principale d'un processus (visible, pas une fenêtre d'outil) : le gestionnaire.
  public static string MainRect(int pid) {
    string res = "";
    EnumWindows((h, l) => {
      int wp; GetWindowThreadProcessId(h, out wp);
      if (res != "" || wp != pid || !IsWindowVisible(h) || ((long)GetWindowLongPtr(h, -20) & 0x80) != 0) return true;
      R r; GetWindowRect(h, out r);
      if (r.Rt - r.L > 250 && r.B - r.T > 300) res = r.L + "," + r.T + "," + r.Rt + "," + r.B;
      return true;
    }, IntPtr.Zero);
    return res;
  }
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
# Boutons de la barre des tâches (UI Automation) : les notes ne doivent pas y figurer, seul le gestionnaire (fenêtre
# de configuration) en a un quand il est ouvert. Le Bloc-notes sert de témoin : le détecteur doit le voir.
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
function TaskbarButtons {
  try {
    $ae = [System.Windows.Automation.AutomationElement]
    $tray = $ae::RootElement.FindFirst("Children", (New-Object System.Windows.Automation.PropertyCondition($ae::ClassNameProperty, "Shell_TrayWnd")))
    $btn = New-Object System.Windows.Automation.PropertyCondition($ae::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    return @($tray.FindAll("Descendants", $btn) | ForEach-Object { $_.Current.Name })
  } catch { return @("erreur : $_") }
}
function Taskbar($tag) {
  $t = TaskbarButtons
  $r["barre_${tag}"] = $t -join " | "
  $r["barre_${tag}_stickit"] = @($t | Where-Object { $_ -match "Stick" }).Count
  Write-Host "Barre des tâches ($tag) : $($t -join ' | ')"
}
New-Item -ItemType Directory -Force $Out | Out-Null

# Capture rapide d'une zone de l'écran pendant une action (clignotements, images intermédiaires) : seules les images
# qui changent sont gardées, puis assemblées en planche avec l'instant de chacune. Capture par GDI (BitBlt).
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
  $r["burst_$name"] = "$n images distinctes / $([Burst]::Total) captures"
  Write-Host "Rafale $name : $($r["burst_$name"])"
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
BurstStart 380 60 340 340 3500
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace.txt"
Start-Sleep 5
BurstSave "demarrage"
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
Taskbar "demarrage"
$r.gpu_modules = @($mods | Where-Object { $_ -match "d3d|dxgi|opengl|vulkan|dcomp|d2d|nvapi|amdxc|igd|wgl|webview" })

# Survol du bandeau : boutons et infobulle.
Clean; Point 294 57; Fg "survol"; Start-Sleep -Milliseconds 900; Shot "2-survol"
# Édition : clic dans le texte, fin de ligne, saisie avec markdown.
Write-Host "Ordre Z :"; Write-Host ([M]::ZOrder(200, 237))
Clean; Click 200 237; Fg "clic"; Keys "{END} bio et **frais**"; Shot "3-edition"
# Sélection à la souris : barre de format contextuelle.
Clean; Drag 60 145 300 168; Shot "4-selection"
Keys "^b"; Shot "5-gras"
# Menu « ... » (menu personnalisé).
Clean; Click 323 57; Start-Sleep -Milliseconds 600; Shot "6-menu"; Keys "{ESC}"
# Deuxième ouverture (le menu réutilise sa fenêtre), puis nouveau clic sur le bouton alors que le menu est ouvert.
Clean; BurstStart 200 40 420 520; Click 323 57; Start-Sleep -Milliseconds 700; BurstSave "menu-2e-ouverture"
BurstStart 200 40 420 520; Click 323 57; Start-Sleep -Milliseconds 700; BurstSave "menu-bouton-reclic"; Shot "6b-menu-reclic"; Keys "{ESC}"
# Clic droit : menu personnalisé (fenêtre à part) ; il se ferme à un clic ailleurs, puis à Échap.
Clean; Click 200 300; Point 200 300; [M]::mouse_event(8,0,0,0,0); Start-Sleep -Milliseconds 60; [M]::mouse_event(16,0,0,0,0); Start-Sleep -Milliseconds 700; Shot "7-clic-droit"; Taskbar "menu_ouvert"
Click 900 700; Start-Sleep -Milliseconds 700; Shot "7-clic-droit-ferme-clic"
Clean; BurstStart 180 260 280 500; Point 200 300; [M]::mouse_event(8,0,0,0,0); Start-Sleep -Milliseconds 60; [M]::mouse_event(16,0,0,0,0); Start-Sleep -Milliseconds 700; BurstSave "clic-droit-2e-ouverture"; Keys "{ESC}"; Start-Sleep -Milliseconds 500; Shot "7-clic-droit-ferme-echap"
# Alt+↑ : déplacement de ligne (comme VS Code) ; double-clic sur le bandeau : renommer la note.
Clean; Click 200 237; Keys "%{UP}"; Shot "7a-alt-haut"
Clean; DClick 790 137; Start-Sleep -Milliseconds 400; Keys "Mon nom{ENTER}"; Shot "7b-renommer"

# Ordre des notes : la note active doit passer devant les autres notes. « Emojis » (400,400) est remontée sur « Idées »
# (400,80) : après le déplacement elle est active, donc devant ; un clic sur « Idées » la remet devant, et ainsi de suite.
# Deux cas : sans fenêtre d'application (bureau affiché, notes au-dessus) et avec un Bloc-notes visible (notes au fond).
function TestOrdre($tag) {
  & Clean; Drag 470 417 470 300; Start-Sleep -Milliseconds 500
  $r["z_${tag}_apres_deplacement"] = [M]::TopAt(550, 350)
  $r["z_${tag}_emojis_devant_apres_deplacement"] = -not ($r["z_${tag}_apres_deplacement"] -like "400,80,*")
  & Clean; Click 550 95; Start-Sleep -Milliseconds 500; Shot "7c-ordre-idees-$tag"
  $r["z_${tag}_apres_clic_idees"] = [M]::TopAt(550, 350)
  $r["z_${tag}_idees_devant"] = ($r["z_${tag}_apres_clic_idees"] -like "400,80,*")
  & Clean; Click 550 500; Start-Sleep -Milliseconds 500; Shot "7d-ordre-emojis-$tag"
  $r["z_${tag}_apres_clic_emojis"] = [M]::TopAt(550, 350)
  $r["z_${tag}_emojis_devant"] = -not ($r["z_${tag}_apres_clic_emojis"] -like "400,80,*")
  & Clean; Drag 470 300 470 417; Start-Sleep -Milliseconds 500
}
TestOrdre "bureau"
$np = Start-Process notepad -PassThru; Start-Sleep 3
$r.z_bloc_notes_deplace = [M]::MoveByClass("Notepad", 0, 500, 390, 200); Start-Sleep 2
TestOrdre "appli"
Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1

# Bureau affiché, deux notes qui se chevauchent : une application qui s'ouvre sans les couvrir (notes au fond), puis
# se réduit (notes devant le bureau), ne doit pas inverser leur ordre. Essai avec chacune des deux notes devant.
function TestBascule($tag, $y, $idees) {
  & Clean; Drag 470 417 470 300; Start-Sleep -Milliseconds 500
  & Clean; Click 550 $y; Start-Sleep -Milliseconds 500
  $np = Start-Process notepad -PassThru; Start-Sleep 2
  [void][M]::MoveByClass("Notepad", 0, 500, 390, 200); Start-Sleep 2
  $r["bascule_${tag}_appli"] = [M]::TopAt(550, 350)
  $r["bascule_${tag}_appli_ok"] = (($r["bascule_${tag}_appli"] -like "400,80,*") -eq $idees)
  Shot "7e-bascule-$tag"
  [void][M]::ShowByClass("Notepad", 6); Start-Sleep 2
  $r["bascule_${tag}_bureau"] = [M]::TopAt(550, 350)
  $r["bascule_${tag}_bureau_ok"] = (($r["bascule_${tag}_bureau"] -like "400,80,*") -eq $idees)
  Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1
  & Clean; Drag 470 300 470 417; Start-Sleep -Milliseconds 500
}
TestBascule "idees" 95 $true
TestBascule "emojis" 500 $false

# Afficher le bureau (Win+D, geste à trois doigts) : les notes doivent rester visibles, devant le bureau, puis
# redescendre derrière les fenêtres quand elles reviennent. Un Bloc-notes agrandi sert de fenêtre à réduire ;
# la note « Idées » (non épinglée, 400,80) sert de témoin.
function TestBureau($tag) {
  $np = Start-Process notepad -PassThru -WindowStyle Maximized; Start-Sleep 3; Clean
  $r["${tag}_sous_bloc_notes"] = -not (NoteVisible 550 250)
  Shot "9a-$tag-bloc-notes"
  if ($tag -eq "avec") {
    Taskbar "bloc_notes"
    # Rafale : le Bloc-notes agrandi se réduit (animation activée) ; les notes doivent se découvrir derrière lui,
    # sans passer devant pendant l'animation.
    $r.animation_reduction = [M]::MinAnimate($true)
    BurstStart 380 60 340 340 1200; [void][M]::ShowByClass("Notepad", 6); Start-Sleep -Milliseconds 1300; BurstSave "reduction"
    $r.reduction_visible = NoteVisible 550 250
    [void][M]::MinAnimate($false); [void][M]::ShowByClass("Notepad", 3); Start-Sleep 2; & Clean
  }
  (New-Object -ComObject Shell.Application).ToggleDesktop(); Start-Sleep 3
  $r["${tag}_visible_apres_toggledesktop"] = NoteVisible 550 250
  Write-Host "Ordre Z après ToggleDesktop ($tag) :"; Write-Host ([M]::ZOrder(550, 250)); Shot "9b-$tag-bureau-com"
  # Rafale : les notes doivent passer derrière le Bloc-notes dès sa restauration, sans délai visible.
  if ($tag -eq "avec") { BurstStart 380 60 340 340 1500 }
  (New-Object -ComObject Shell.Application).ToggleDesktop(); Start-Sleep 3
  if ($tag -eq "avec") { BurstSave "restauration" }
  $r["${tag}_cachee_apres_restauration"] = -not (NoteVisible 550 250)
  Shot "9c-$tag-restaure-com"
  if ($tag -eq "avec") { BurstStart 380 60 340 340 1200 }
  [M]::WinD(); Start-Sleep 3
  if ($tag -eq "avec") { BurstSave "win-d" }
  $r["${tag}_visible_apres_win_d"] = NoteVisible 550 250
  if ($tag -eq "avec") { Taskbar "apres_win_d" }
  Write-Host "Ordre Z après Win+D ($tag) :"; Write-Host ([M]::ZOrder(550, 250)); Shot "9d-$tag-bureau-win-d"
  [M]::WinD(); Start-Sleep 3
  $r["${tag}_cachee_apres_restauration_win_d"] = -not (NoteVisible 550 250)
  Shot "9e-$tag-restaure-win-d"
  Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1
}
TestBureau "avec"

# Fenêtres qui restent affichées au Win+D (toujours au-dessus, ou sans bouton Réduire, comme certains outils de
# fabricant sur les portables) : les notes doivent quand même passer devant le bureau.
function TestFantome($tag, $opts) {
  $np = Start-Process notepad -PassThru -WindowStyle Maximized; Start-Sleep 3; & Clean
  $ps = "Add-Type -A System.Windows.Forms; `$f = New-Object Windows.Forms.Form; `$f.StartPosition = 'Manual'; `$f.Location = '900,520'; `$f.Size = '300,180'; `$f.Text = 'Fantome'; $opts; [void]`$f.ShowDialog()"
  $fp = Start-Process powershell -ArgumentList "-NoProfile", "-Command", $ps -PassThru; Start-Sleep 4
  [M]::WinD(); Start-Sleep 3
  $r["fantome_${tag}_reste_visible"] = ([M]::Probe(1050, 600) -like "*pid $($fp.Id)")
  $r["fantome_${tag}_note_visible"] = NoteVisible 550 250
  Shot "9f-fantome-$tag"
  [M]::WinD(); Start-Sleep 2
  Stop-Process -Id $fp.Id -Force -ErrorAction SilentlyContinue; Stop-Process -Id $np.Id -Force -ErrorAction SilentlyContinue; Start-Sleep 1
}
TestFantome "devant" "`$f.TopMost = `$true"
TestFantome "sans_reduire" "`$f.MinimizeBox = `$false"

# Seconde instance : réveille la première, qui affiche le gestionnaire.
Start-Process $Exe; Start-Sleep 3; Shot "8-gestionnaire"; Taskbar "gestionnaire"
# Gestionnaire : masquer la note « Idées » (3e ligne) avec l'œil, puis la réafficher.
$mr = [M]::MainRect($p.Id) -split ","
$r.gestionnaire_rect = $mr -join ","
if ($mr.Count -eq 4) {
  $ex = [int]$mr[2] - 70; $ey = [int]$mr[1] + 191 + 116
  Clean; Click $ex $ey; Start-Sleep 1
  BurstStart 380 60 340 340; Click $ex $ey; Start-Sleep -Milliseconds 900; BurstSave "gestionnaire-afficher"; Shot "8b-gestionnaire-afficher"
  Keys "%{F4}"; Start-Sleep 1
}
# Nouvelle note (Ctrl+N) depuis « Courses », puis fermeture (Ctrl+W).
Clean; Click 200 237; BurstStart 40 40 420 480 1200; Keys "^n"; Start-Sleep -Milliseconds 900; BurstSave "nouvelle-note"; Keys "^w"
$p.Refresh(); $r.working_set_after_mb = [math]::Round($p.WorkingSet64 / 1MB, 1); $r.peak_working_set_mb = [math]::Round($p.PeakWorkingSet64 / 1MB, 1)
$r.second_instance_exited = (@(Get-Process stick-it -ErrorAction SilentlyContinue).Count -eq 1)
# Même essai sans la surveillance du bureau (STICKIT_DESKTOP_WATCH=0) : montre ce que la correction change.
Stop-Process -Id $p.Id -Force; Start-Sleep 2
$env:STICKIT_DESKTOP_WATCH = "0"
$p = Start-Process $Exe -PassThru -RedirectStandardError "$Out\trace-sans.txt"; Start-Sleep 5
TestBureau "sans"
Remove-Item Env:\STICKIT_DESKTOP_WATCH
Stop-Process -Id $p.Id -Force
Get-ChildItem $dir | Out-File "$Out\notes.txt"
Get-Content (Join-Path $dir "a.md") | Out-File "$Out\a.md"
$r | ConvertTo-Json -Depth 5 | Out-File "$Out\results.json" -Encoding utf8
Get-Content "$Out\results.json"
