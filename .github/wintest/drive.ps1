$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -ReferencedAssemblies System.Drawing, System.Windows.Forms -TypeDefinition @'
using System; using System.Collections.Generic; using System.Drawing; using System.Runtime.InteropServices; using System.Text; using System.Threading; using System.Diagnostics;
public static class U {
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr e);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  delegate bool E(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(E e, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct R { public int l,t,r,b; }
  public static void Keys(params byte[] ks) { foreach (var k in ks) keybd_event(k,0,0,UIntPtr.Zero); Thread.Sleep(30); for (int i=ks.Length-1;i>=0;i--) keybd_event(ks[i],0,2,UIntPtr.Zero); }
  public static void Move(int x,int y){ SetCursorPos(x,y); mouse_event(1,1,0,0,UIntPtr.Zero); }
  public static void Click(int x,int y){ Move(x,y); Thread.Sleep(250); mouse_event(2,0,0,0,UIntPtr.Zero); Thread.Sleep(40); mouse_event(4,0,0,0,UIntPtr.Zero); }
  static Size Screen(){ var b=System.Windows.Forms.Screen.PrimaryScreen.Bounds; return new Size(b.Width,b.Height); }
  public static Bitmap Grab(){ var s=Screen(); var b=new Bitmap(s.Width,s.Height); using(var g=Graphics.FromImage(b)) g.CopyFromScreen(0,0,0,0,s); return b; }
  // Pictures as fast as they come for `ms`, saved afterwards.
  public static void Burst(string dir,string name,int ms){ var t=Stopwatch.StartNew(); var l=new List<KeyValuePair<long,Bitmap>>(); while(t.ElapsedMilliseconds<ms){ long at=t.ElapsedMilliseconds; l.Add(new KeyValuePair<long,Bitmap>(at,Grab())); }
    foreach(var p in l) p.Value.Save(dir+"/"+name+"-"+p.Key.ToString("0000")+"ms.png"); Console.WriteLine(name+": "+l.Count+" pictures"); }
  // How far out the pane is, many times a second: one row of the screen.
  public static string Slide(int ms){ var t=Stopwatch.StartNew(); var o=new StringBuilder(); int last=-1; int n=0; using(var b=new Bitmap(440,1)) using(var g=Graphics.FromImage(b)) while(t.ElapsedMilliseconds<ms){ g.CopyFromScreen(0,250,0,0,new Size(440,1)); long at=t.ElapsedMilliseconds; int w=0; while(w<440 && b.GetPixel(w,0).GetBrightness()>0.78) w++; n++; if(w!=last){ o.Append(at+"ms:"+w+" "); last=w; } } return o+"("+n+" looks)"; }
  public static string Windows(int pid){ var o=new StringBuilder(); EnumWindows((h,l)=>{ uint p; GetWindowThreadProcessId(h,out p); if(p==pid && IsWindowVisible(h)){ R r; GetWindowRect(h,out r); var s=new StringBuilder(200); GetWindowText(h,s,200); if(r.r-r.l>1) o.Append("["+s+" "+r.l+","+r.t+" "+(r.r-r.l)+"x"+(r.b-r.t)+"] "); } return true; },IntPtr.Zero); uint f; GetWindowThreadProcessId(GetForegroundWindow(),out f); return o+(f==pid?"keyboard here":"keyboard elsewhere"); }
}
'@
[void][U]::SetProcessDPIAware()
[Console]::OutputEncoding=[Text.Encoding]::UTF8; $shots = New-Item -ItemType Directory -Force shots; $recs = New-Item -ItemType Directory -Force "$env:RUNNER_TEMP/recs"
$conf = New-Item -ItemType Directory -Force "$env:RUNNER_TEMP/conf/apps"; $env:NEO_CONFIG_DIR = "$env:RUNNER_TEMP/conf"
"launch-at-startup = false" | Set-Content "$conf/neo-recorder.toml"
$exe = (Resolve-Path target/release/neo-recorder.exe).Path
Get-CimInstance Win32_VideoController | ForEach-Object { "display adapter: $($_.Name) $($_.CurrentHorizontalResolution)x$($_.CurrentVerticalResolution)" }
ffmpeg -y -loglevel error -f lavfi -i testsrc2=s=1280x720:d=6 -pix_fmt yuv420p "$recs/Neo Recording 2026-12-24 at 19.17.00.mp4"
ffmpeg -y -loglevel error -f lavfi -i smptebars=s=1280x720:d=5 -pix_fmt yuv420p "$recs/Neo Recording 2026-12-23 at 08.05.00.mp4"
$np = Start-Process notepad -PassThru; Start-Sleep 2
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; [U]::Move($b.Width*3/4, $b.Height/2)
function Start-Cap([string[]]$more) { Start-Process $exe -ArgumentList (@('--dir', "`"$recs`"", '--hidden') + $more) -PassThru -RedirectStandardError "shots/err.txt" -RedirectStandardOutput "shots/out.txt" }
function Say($n) { "$n : alive=$(-not $app.HasExited) windows=$([U]::Windows($app.Id)) recordings=$((Get-ChildItem $recs *.mp4).Count)" }
function Shot($n) { $i=[U]::Grab(); $i.Save("$shots/$n.png"); $i.Dispose(); Say $n }
$CTRL=0x11; $SHIFT=0x10
function Busy($what) { $p=Get-Process -Id $app.Id; $c0=$p.TotalProcessorTime; Start-Sleep 5; $p.Refresh(); "$what, processor use: $([math]::Round(($p.TotalProcessorTime-$c0).TotalSeconds/5*100))% of a core, memory $([math]::Round($p.WorkingSet64/1MB)) MB" }
$app = Start-Cap @('--include-bar'); Start-Sleep 5; Busy 'never opened'
foreach ($n in 1..4) { [U]::Keys($CTRL,$SHIFT,0x52); "out ${n}: $([U]::Slide(900))"; Start-Sleep 1; [U]::Keys(0x1B); "back ${n}: $([U]::Slide(700))"; Start-Sleep 1 }
$app.Kill(); $app.WaitForExit(); Start-Sleep 1; $app = Start-Cap @('--include-bar'); Start-Sleep 5
Shot '00-before'
[U]::Keys($CTRL,$SHIFT,0x52); [U]::Burst($shots,'10-out',900); Start-Sleep 1; Shot '11-open'
[U]::Keys(0x1B); [U]::Burst($shots,'20-back',700); Start-Sleep 1; Shot '21-gone'
[U]::Keys($CTRL,$SHIFT,0x52); Start-Sleep 2
[U]::Click(200,500); Start-Sleep 3; Shot '30-player'
[U]::Keys(0x1B); Start-Sleep 1; Shot '31-player-closed'
[U]::Click(342,35); Start-Sleep 1; Shot '32-settings'
[U]::Keys(0x1B); Start-Sleep 1
[U]::Click($b.Width-60, $b.Height/2); Start-Sleep 1; Shot '33-clicked-beside'
"second copy:"; $t = Get-Date
$app.Kill(); $app.WaitForExit(); Start-Sleep 1; Get-Content shots/err.txt
# As people run it: left out of pictures, and one copy only.
$app = Start-Cap @(); Start-Sleep 4
[U]::Keys($CTRL,$SHIFT,0x52); Start-Sleep 2; Shot '40-left-out-of-pictures'
[U]::Keys(0x1B); Start-Sleep 1
$again = Start-Process $exe -PassThru; [void]$again.WaitForExit(8000); "second copy ended by itself: $($again.HasExited)"; if (-not $again.HasExited) { $again.Kill() }
Start-Sleep 1; Say 'after second copy'
[U]::Click(140,145); Start-Sleep 6; Shot '50-recording'
[U]::Keys($CTRL,$SHIFT,0x52); Start-Sleep 5; Shot '51-stopped'
Get-ChildItem $recs | ForEach-Object { "$($_.Name) $($_.Length)" }
$new = Get-ChildItem $recs *.mp4 | Sort-Object LastWriteTime | Select-Object -Last 1
ffprobe -v error -show_entries stream=codec_name,width,height:format=duration -of compact $new.FullName
ffmpeg -y -loglevel error -ss 1.5 -i $new.FullName -frames:v 1 "shots/52-frame-of-recording.png"
Busy 'pane open'; [U]::Keys(0x1B); Start-Sleep 2; Busy 'hidden'
#=$p.TotalProcessorTime; Start-Sleep 5; $p.Refresh(); "hidden, processor use: $([math]::Round(($p.TotalProcessorTime-$c0).TotalSeconds/5*100))% of a core, memory $([math]::Round($p.WorkingSet64/1MB)) MB"
$app.Kill(); Get-Content shots/err.txt, shots/out.txt; $np.Kill()
exit 0
