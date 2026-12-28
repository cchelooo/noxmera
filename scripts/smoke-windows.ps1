# Opens every secondary window of an isolated launcher with the real EXE, asking
# twice in a row, and checks that exactly one appears and that all close cleanly.
# Windows show on the desktop while it runs. Needs PowerShell 7.
param([string]$Exe = 'target/release/noxmera-native.exe')
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;using System.Collections.Generic;using System.Text;using System.Runtime.InteropServices;
public static class S{
 public delegate bool CB(IntPtr w,IntPtr d);
 [StructLayout(LayoutKind.Sequential)] public struct R{public int L,T,Rr,B;}
 [DllImport("user32.dll")] static extern bool EnumWindows(CB c,IntPtr d);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w,out uint p);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w,StringBuilder t,int n);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,uint m,IntPtr a,IntPtr b);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr w,out R r);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w,out R r);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w,IntPtr a,int x,int y,int cx,int cy,uint f);
 public static List<KeyValuePair<IntPtr,string>> All(uint pid){var l=new List<KeyValuePair<IntPtr,string>>();EnumWindows((w,d)=>{uint o;GetWindowThreadProcessId(w,out o);if(o==pid&&IsWindowVisible(w)){var s=new StringBuilder(256);GetWindowText(w,s,256);if(s.Length>0)l.Add(new KeyValuePair<IntPtr,string>(w,s.ToString()));}return true;},IntPtr.Zero);return l;}
 public static void Click(IntPtr w,int x,int y,bool right){var p=new IntPtr((y<<16)|(x&65535));PostMessage(w,0x200,IntPtr.Zero,p);PostMessage(w,right?0x204u:0x201u,new IntPtr(right?2:1),p);PostMessage(w,right?0x205u:0x202u,IntPtr.Zero,p);}
}
'@
$root = Join-Path ([IO.Path]::GetTempPath()) ('nox-win-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Force "$root/instances/Smoke"
[IO.File]::WriteAllText("$root/launcher-settings.json", '{"check_updates":false}')
[IO.File]::WriteAllText("$root/native-theme.json", '{"mode":"dark","language":"english","logo":"color"}')
[IO.File]::WriteAllText("$root/instances/Smoke/instance.json", '{"name":"Smoke","version":"1.21.1","group":"ungrouped","loader":"fabric","loaderVersion":"0.16.9"}')
# A mod that needs another one: its instance has a conflict to show.
$null = New-Item -ItemType Directory -Force "$root/instances/Smoke/mods", "$root/jar"
[IO.File]::WriteAllText("$root/jar/fabric.mod.json", '{"schemaVersion":1,"id":"smoke","version":"1.0.0","depends":{"smoke-missing":"*"}}')
[IO.Compression.ZipFile]::CreateFromDirectory("$root/jar", "$root/instances/Smoke/mods/smoke.jar")
$env:NOXMERA_DATA_DIR = $root
$p = $null; $script:bad = @(); $script:good = 0
function Windows { [S]::All($p.Id) }
function Wait-Title([string]$Title) { for ($i = 0; $i -lt 60; $i++) { $w = @(Windows | Where-Object Value -EQ $Title); if ($w.Count) { return $w[0].Key }; Start-Sleep -Milliseconds 100 }; return [IntPtr]::Zero }
function Find([IntPtr]$H, [string]$Name, [int]$Tries = 30) {
    for ($i = 0; $i -lt $Tries; $i++) {
        $e = [Windows.Automation.AutomationElement]::FromHandle($H).FindFirst('Descendants', [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $Name))
        if ($e) { return $e }; Start-Sleep -Milliseconds 100
    }
}
function Names([IntPtr]$H) { ([Windows.Automation.AutomationElement]::FromHandle($H).FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name } | Where-Object { $_ } | Select-Object -Unique) -join ' · ' }
function Press([IntPtr]$H, [string]$Name, [int]$Times = 1) {
    $e = Find $H $Name
    if (-not $e) { $script:bad += "no element '$Name' in: $(Names $H)"; return $false }
    $i = $null
    if ($e.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$i)) { for ($n = 0; $n -lt $Times; $n++) { $i.Invoke() } }
    else {
        $b = $e.Current.BoundingRectangle; $o = New-Object S+R; $null = [S]::GetWindowRect($H, [ref]$o)
        for ($n = 0; $n -lt $Times; $n++) { [S]::Click($H, [int]($b.X + $b.Width / 2 - $o.L), [int]($b.Y + $b.Height / 2 - $o.T), $false) }
    }
    return $true
}
# Runs $Open (asks twice), then expects one new window; returns it.
function Expect-One([string]$Label, [scriptblock]$Open) {
    $before = @(Windows | ForEach-Object Key)
    & $Open
    Start-Sleep -Milliseconds 1800
    $new = @(Windows | Where-Object { $_.Key -notin $before })
    if ($new.Count -ne 1) { $script:bad += "$Label -> $($new.Count) windows: $(($new | ForEach-Object Value) -join ', ')"; foreach ($w in ($new | Select-Object -Skip 1)) { Close $w.Key }; if (-not $new.Count) { return [IntPtr]::Zero } }
    else { $script:good++; Write-Host "ok  $Label -> '$($new[0].Value)'" }
    return $new[0].Key
}
function Place([IntPtr]$H) { $r = New-Object S+R; $null = [S]::GetWindowRect($H, [ref]$r); "$($r.L),$($r.T),$($r.Rr),$($r.B)" }
function Close([IntPtr]$H) { $null = [S]::PostMessage($H, 0x10, [IntPtr]::Zero, [IntPtr]::Zero); Start-Sleep -Milliseconds 500 }
function Menu([IntPtr]$H) { $c = Find $H 'Smoke'; $r = $c.Current.BoundingRectangle; $o = New-Object S+R; $null = [S]::GetWindowRect($H, [ref]$o); [S]::Click($H, [int]($r.X + $r.Width / 2 - $o.L), [int]($r.Y + $r.Height / 2 - $o.T), $true); Start-Sleep -Milliseconds 400 }
try {
    $p = Start-Process (Resolve-Path $Exe).Path -PassThru -RedirectStandardError "$root/err.txt"
    $m = Wait-Title 'Noxmera Launcher'; Start-Sleep 2
    $null = [S]::SetWindowPos($m, [IntPtr]::Zero, 40, 40, 1100, 760, 0x14); Start-Sleep 1
    $r = New-Object S+R; $null = [S]::GetClientRect($m, [ref]$r)
    # Settings, and the windows reached from it.
    # By name: a fixed pixel lands on the account button at other display scales.
    $s = Expect-One 'Settings (2 clicks)' { $null = Press $m 'Settings' 2 }
    if ($s -ne [IntPtr]::Zero) {
        $k = Expect-One 'Keyboard shortcuts' { $null = Press $s 'Keyboard shortcuts' 2 }; if ($k -ne [IntPtr]::Zero) { Close $k }
        $null = Press $s 'Java'; Start-Sleep 1; $null = Press $s 'Installations'; Start-Sleep 1
        $j = Expect-One 'Download Java' { $null = Press $s 'Download Java' 2 }; if ($j -ne [IntPtr]::Zero) { Close $j }
        # It opens where it was closed, and as big.
        $null = [S]::SetWindowPos($s, [IntPtr]::Zero, 90, 70, 860, 620, 0x14); Start-Sleep -Milliseconds 500
        $was = Place $s; Close $s
        $s = Expect-One 'Settings again' { $null = Press $m 'Settings' 1 }
        if ($s -ne [IntPtr]::Zero) { if ((Place $s) -ne $was) { $script:bad += "Settings was closed at $was and opened at $(Place $s)" }; Close $s }
    }
    # The instance's windows.
    foreach ($item in 'Change icon', 'Share link', 'Edit') {
        Menu $m
        $w = Expect-One $item { $null = Press $m $item 1 }
        if ($w -eq [IntPtr]::Zero) { continue }
        Menu $m; $count = @(Windows).Count; $null = Press $m $item 1; Start-Sleep -Milliseconds 1200
        if (@(Windows).Count -ne $count -and $item -ne 'Share link') { $script:bad += "$item opened again -> $(@(Windows).Count - $count) extra" }
        if ($item -eq 'Edit') {
            $null = Press $w 'Mods'; Start-Sleep 1
            $c = Expect-One 'Conflicts' { $null = Press $w 'See conflicts' 2 }; if ($c -ne [IntPtr]::Zero) { Close $c }
            $d = Expect-One 'Download mods' { $null = Press $w 'Download' 2 }; if ($d -ne [IntPtr]::Zero) { Close $d }
        }
        foreach ($x in @(Windows | Where-Object Key -NE $m)) { Close $x.Key }
    }
    # Sync.
    $null = Press $m 'Sync'; Start-Sleep 1
    foreach ($n in 'Minecraft Settings', 'Sodium Mods Settings', "Xaero's Settings", 'JEI Settings', 'REI Settings', 'EMI Settings', 'Litematica Settings', 'Extras Settings') {
        $w = Expect-One $n { $null = Press $m $n 2 }; if ($w -ne [IntPtr]::Zero) { Close $w }
    }
    $left = @(Windows | Where-Object Key -NE $m); if ($left.Count) { $script:bad += "left open: $(($left | ForEach-Object Value) -join ', ')" }
    Close $m
    if (-not $p.WaitForExit(10000) -or $p.ExitCode -ne 0) { $script:bad += 'did not close normally' }
    # A share link that arrives before the launcher is open.
    [IO.File]::WriteAllText("$root/pending-share.txt", 'noxmera://share/' + ('0' * 32))
    $p = Start-Process (Resolve-Path $Exe).Path -PassThru -RedirectStandardError "$root/err2.txt"
    $m = Wait-Title 'Noxmera Launcher'; Start-Sleep 3
    $null = Find $m "Instances" 50; $names = Names $m
    if ($names -match 'Import from link|From link|Paste|https://…/s/') { $script:good++; Write-Host 'ok  share link before opening -> Import' } else { $script:bad += "share link did not reach Import: $names" }
    if (Test-Path "$root/pending-share.txt") { $script:bad += 'pending link not consumed' }
    Close $m; $null = $p.WaitForExit(10000)
    foreach ($f in 'err.txt', 'err2.txt') { $t = [IO.File]::ReadAllText("$root/$f"); if ($t) { $script:bad += "stderr ${f}: $t" } }
    $errors = @(Get-ChildItem "$root/logs/*.log" | Select-String ' ERROR '); if ($errors.Count) { $script:bad += $errors | ForEach-Object Line }
} finally { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force }; Start-Sleep 1; Remove-Item -Recurse -Force $root -ErrorAction SilentlyContinue }
"$($script:good) ok, $($script:bad.Count) problems"; $script:bad
