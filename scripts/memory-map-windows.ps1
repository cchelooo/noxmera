# Windows memory attribution: private commit and working set by region/module.
# Read-only on the target process (VirtualQueryEx/QueryWorkingSet). Without
# -ProcessId it launches the EXE with a new isolated NOXMERA_DATA_DIR fixture,
# never user data, and stops it afterwards. See docs/performance/RAM_ATLAS_2026-11-17.md.
param(
    [string]$Executable = 'target/release/noxmera-native.exe',
    [int]$Wait = 8,
    [int]$ProcessId = 0,
    [string]$Data,
    [switch]$KeepRunning
)
$ErrorActionPreference = 'Stop'
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class MemMap {
  [StructLayout(LayoutKind.Sequential)] public struct MBI { public IntPtr BaseAddress, AllocationBase; public uint AllocationProtect; public ushort PartitionId; public IntPtr RegionSize; public uint State, Protect, Type; }
  [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a, bool i, int pid);
  [DllImport("kernel32.dll")] static extern IntPtr VirtualQueryEx(IntPtr h, IntPtr addr, out MBI mbi, IntPtr len);
  [DllImport("psapi.dll", CharSet=CharSet.Unicode)] static extern uint GetMappedFileNameW(IntPtr h, IntPtr addr, StringBuilder sb, uint n);
  [DllImport("psapi.dll")] static extern bool QueryWorkingSet(IntPtr h, IntPtr buf, uint size);
  public class Region { public long Base, Size, AllocBase; public uint State, Protect, Type; public string Name; }
  public static List<Region> Walk(int pid, out IntPtr handle) {
    handle = OpenProcess(0x0410, false, pid);
    var list = new List<Region>(); long addr = 0; MBI m; var sb = new StringBuilder(1024);
    var names = new Dictionary<long,string>();
    while (VirtualQueryEx(handle, new IntPtr(addr), out m, new IntPtr(Marshal.SizeOf(typeof(MBI)))) != IntPtr.Zero) {
      long ab = m.AllocationBase.ToInt64();
      string name = null;
      if (m.Type == 0x1000000 || m.Type == 0x40000) {
        if (!names.TryGetValue(ab, out name)) { sb.Clear(); if (GetMappedFileNameW(handle, m.AllocationBase, sb, 1024) > 0) name = sb.ToString(); names[ab] = name; }
      }
      list.Add(new Region { Base = m.BaseAddress.ToInt64(), Size = m.RegionSize.ToInt64(), AllocBase = ab, State = m.State, Protect = m.Protect, Type = m.Type, Name = name });
      long next = m.BaseAddress.ToInt64() + m.RegionSize.ToInt64(); if (next <= addr) break; addr = next;
    }
    return list;
  }
  // Returns page entries: (virtual page address, shared flag)
  public static List<long[]> WorkingSet(IntPtr h) {
    uint size = 1 << 20; IntPtr buf = Marshal.AllocHGlobal((int)size);
    while (!QueryWorkingSet(h, buf, size)) { Marshal.FreeHGlobal(buf); size *= 2; buf = Marshal.AllocHGlobal((int)size); }
    long n = Marshal.ReadInt64(buf); var r = new List<long[]>((int)n);
    for (long i = 0; i < n; i++) { long e = Marshal.ReadInt64(buf, (int)(8 + i * 8)); r.Add(new long[] { e & ~0xFFFL, (e >> 8) & 1 }); }
    Marshal.FreeHGlobal(buf); return r;
  }
}
'@
$proc = $null
if ($ProcessId -eq 0) {
    $exe = (Resolve-Path -LiteralPath $Executable).Path
    if (-not $Data) { $Data = Join-Path $env:TEMP ('noxmera-memmap-' + [Guid]::NewGuid().ToString('N')) }
    $null = New-Item -ItemType Directory -Path $Data -Force
    [IO.File]::WriteAllText((Join-Path $Data 'launcher-settings.json'), '{"check_updates":false,"folders":{"downloads":"downloads"}}')
    [IO.File]::WriteAllText((Join-Path $Data 'native-theme.json'), '{"mode":"dark","language":"english","logo":"color"}')
    $inst = Join-Path $Data 'instances/Memory Fixture'; $null = New-Item -ItemType Directory -Path $inst -Force
    [IO.File]::WriteAllText((Join-Path $inst 'instance.json'), '{"name":"Memory Fixture","version":"1.21.1","group":"ungrouped","loader":"fabric","loaderVersion":"0.16.9"}')
    $env:NOXMERA_DATA_DIR = $Data
    $proc = Start-Process -FilePath $exe -PassThru -WindowStyle Normal
    Start-Sleep -Seconds $Wait
    $ProcessId = $proc.Id
}
$p = Get-Process -Id $ProcessId; $p.Refresh()
$h = [IntPtr]::Zero
$regions = [MemMap]::Walk($ProcessId, [ref]$h)
$MB = 1MB
function Kind($r) {
    switch ($r.Type) { 0x1000000 { 'image' } 0x40000 { 'mapped' } 0x20000 { 'private' } default { 'free' } }
}
$committed = $regions | Where-Object { $_.State -eq 0x1000 }
# Private commit: MEM_PRIVATE committed (+ writable/writecopy image/mapped pages counted as commit)
$writable = { param($pr) ($pr -band 0xCC) -ne 0 }  # RW, WC, ERW, EWC
"PID $ProcessId  PrivateMemorySize64 {0:N2} MiB  WorkingSet {1:N2} MiB  Threads {2}" -f ($p.PrivateMemorySize64/$MB), ($p.WorkingSet64/$MB), $p.Threads.Count
$priv = $committed | Where-Object { $_.Type -eq 0x20000 }
"MEM_PRIVATE committed: {0:N2} MiB in {1} regions" -f (($priv | Measure-Object Size -Sum).Sum/$MB), $priv.Count
$imgw = $committed | Where-Object { $_.Type -ne 0x20000 -and (& $writable $_.Protect) }
"Image/mapped writable committed: {0:N2} MiB" -f (($imgw | Measure-Object Size -Sum).Sum/$MB)
"--- top private allocations (by AllocationBase) ---"
$priv | Group-Object AllocBase | ForEach-Object { [pscustomobject]@{ Base = '{0:X}' -f [long]$_.Name; MiB = [math]::Round((($_.Group | Measure-Object Size -Sum).Sum)/$MB,2); Regions = $_.Count; Prot = (($_.Group | ForEach-Object { '{0:X}' -f $_.Protect }) | Select-Object -Unique) -join ',' } } | Sort-Object MiB -Descending | Select-Object -First 25 | Format-Table -AutoSize | Out-String -Width 200
"--- private size histogram ---"
$priv | Group-Object AllocBase | ForEach-Object { ($_.Group | Measure-Object Size -Sum).Sum } | Group-Object { if ($_ -lt 64KB) {'<64K'} elseif ($_ -lt 1MB) {'64K-1M'} elseif ($_ -lt 4MB) {'1-4M'} elseif ($_ -lt 16MB) {'4-16M'} else {'>=16M'} } | ForEach-Object { '{0,-8} count {1,4}  {2,8:N2} MiB' -f $_.Name, $_.Count, (($_.Group | Measure-Object -Sum).Sum/$MB) }
"--- writable image commit by module ---"
$imgw | Group-Object Name | ForEach-Object { [pscustomobject]@{ MiB = [math]::Round((($_.Group | Measure-Object Size -Sum).Sum)/$MB,2); Name = $(if ($_.Name) { Split-Path -Leaf ([string]$_.Name) } else { "<anon>" }); Kind = (Kind $_.Group[0]) } } | Sort-Object MiB -Descending | Select-Object -First 15 | Format-Table -AutoSize | Out-String -Width 200
# Working set attribution
$ws = [MemMap]::WorkingSet($h)
$sorted = $regions | Sort-Object Base
$bases = [long[]]($sorted | ForEach-Object { $_.Base })
$acc = @{}
foreach ($e in $ws) {
    $a = $e[0]; $lo = 0; $hi = $bases.Length - 1
    while ($lo -lt $hi) { $mid = [int](($lo + $hi + 1) / 2); if ($bases[$mid] -le $a) { $lo = $mid } else { $hi = $mid - 1 } }
    $r = $sorted[$lo]
    $k = Kind $r
    $label = if ($k -eq 'image' -or $k -eq 'mapped') { $k + ':' + $(if ($r.Name) { Split-Path -Leaf ([string]$r.Name) } else { '<anon>' }) } else { $k }
    $label += $(if ($e[1] -eq 1) { ' [shared]' } else { ' [private]' })
    $acc[$label] = 1 + [int]$acc[$label]
}
"--- working set by owner (pages*4K) total {0:N2} MiB ---" -f ($ws.Count*4KB/$MB)
$acc.GetEnumerator() | ForEach-Object { [pscustomobject]@{ MiB = [math]::Round($_.Value*4KB/$MB,2); Owner = $_.Key } } | Sort-Object MiB -Descending | Select-Object -First 30 | Format-Table -AutoSize | Out-String -Width 200
$wsPriv = ($ws | Where-Object { $_[1] -eq 0 }).Count * 4KB / $MB
"Working set private pages: {0:N2} MiB" -f $wsPriv
if ($proc -and -not $KeepRunning) { Stop-Process -Id $proc.Id; Remove-Item -Recurse -Force $Data -ErrorAction SilentlyContinue }
