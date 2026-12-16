# Banc d'essai : lance chaque version sur le même poste, capture l'écran, mesure RAM / CPU / modules chargés.
param([string]$Out = "bench-out")
$ErrorActionPreference = "Continue"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class M { [DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }
"@
[void][M]::SetProcessDPIAware()
New-Item -ItemType Directory -Force $Out | Out-Null
$scr = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
function Shot($path) {
  $bmp = New-Object System.Drawing.Bitmap $scr.Width, $scr.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($scr.Location, [System.Drawing.Point]::Empty, $scr.Size)
  $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $bmp.Dispose()
}
function Move($x, $y) { [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point($x, $y); Start-Sleep -Milliseconds 400 }
function Click($x, $y) { Move $x $y; [M]::mouse_event(2,0,0,0,0); Start-Sleep -Milliseconds 80; [M]::mouse_event(4,0,0,0,0); Start-Sleep -Milliseconds 600 }

$results = @{ screen = "$($scr.Width)x$($scr.Height)"; os = [System.Environment]::OSVersion.VersionString; cpus = [Environment]::ProcessorCount }
$apps = @(
  @{ name = "win32"; exe = "target\release\stick-it.exe"; menu = @(325, 54); text = @(200, 330) },
  @{ name = "slint"; exe = "poc-slint\target\release\stickit-slint.exe"; menu = @(321, 57); text = @(200, 330) }
)
foreach ($a in $apps) {
  $n = $a.name
  $dir = Join-Path $env:RUNNER_TEMP "notes-$n"
  Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
  Copy-Item -Recurse bench\demo $dir
  $env:STICKIT_DIR = $dir
  Get-Process | Where-Object { $_.MainWindowTitle -eq 'System Properties' } | Stop-Process -Force -ErrorAction SilentlyContinue
  (New-Object -ComObject Shell.Application).MinimizeAll(); Start-Sleep 2
  Move 900 600
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process $a.exe -PassThru
  while ($p.MainWindowHandle -eq 0 -and $sw.Elapsed.TotalSeconds -lt 15 -and -not $p.HasExited) { Start-Sleep -Milliseconds 50; $p.Refresh() }
  $results[$n] = @{ startup_to_window_ms = [int]$sw.ElapsedMilliseconds; exe_bytes = (Get-Item $a.exe).Length }
  Start-Sleep 5
  Shot "$Out\$n-1-repos.png"
  $p.Refresh()
  $r = $results[$n]
  $r.working_set_mb = [math]::Round($p.WorkingSet64 / 1MB, 1)
  $r.private_mb = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
  $r.peak_working_set_mb = [math]::Round($p.PeakWorkingSet64 / 1MB, 1)
  $r.threads = $p.Threads.Count; $r.handles = $p.HandleCount
  # CPU au repos sur 15 s
  $c0 = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 15; $p.Refresh(); $c1 = $p.TotalProcessorTime.TotalMilliseconds
  $r.idle_cpu_ms_per_15s = [math]::Round($c1 - $c0, 1)
  $r.idle_cpu_percent = [math]::Round(($c1 - $c0) / 15000 / $results.cpus * 100, 3)
  # Modules : y a-t-il du GPU / de l'accélération ?
  $mods = $p.Modules | ForEach-Object { $_.ModuleName.ToLower() } | Sort-Object -Unique
  $mods | Out-File "$Out\$n-modules.txt"
  $r.modules_total = $mods.Count
  $r.gpu_modules = @($mods | Where-Object { $_ -match "d3d|dxgi|opengl|vulkan|dcomp|d2d|nvapi|amdxc|igd|wgl|dwrite|webview" })
  try {
    $gpu = (Get-Counter "\GPU Engine(pid_$($p.Id)*)\Utilization Percentage" -ErrorAction Stop).CounterSamples | Measure-Object CookedValue -Sum
    $r.gpu_engine_percent = $gpu.Sum
  } catch { $r.gpu_engine_percent = "indisponible (pas de GPU sur le poste de test)" }
  # Interactions : survol, menu, saisie
  Move $a.menu[0] $a.menu[1]; Shot "$Out\$n-2-survol.png"
  Click $a.menu[0] $a.menu[1]; Start-Sleep -Milliseconds 500; Shot "$Out\$n-3-menu.png"
  [System.Windows.Forms.SendKeys]::SendWait("{ESC}"); Click 20 700
  Click $a.text[0] $a.text[1]
  [System.Windows.Forms.SendKeys]::SendWait("{END} Ajout **gras** et ==surlignage==")
  Start-Sleep -Milliseconds 900; Shot "$Out\$n-4-edition.png"
  $p.Refresh(); $r.working_set_after_edit_mb = [math]::Round($p.WorkingSet64 / 1MB, 1)
  Stop-Process -Id $p.Id -Force
  Start-Sleep 2
}
$results | ConvertTo-Json -Depth 5 | Out-File "$Out\results.json" -Encoding utf8
Get-Content "$Out\results.json"
