param(
    [string]$Executable = 'target/release/noxmera-native.exe',
    [string]$OutputDirectory,
    [ValidateSet('Idle', 'Views', 'Screenshots', 'Catalog', 'CloseMain')][string]$Scenario = 'Views',
    [ValidateRange(640, 3840)][int]$Width = 960,
    [ValidateRange(480, 2160)][int]$Height = 640,
    [ValidateRange(1, 30)][int]$Samples = 5,
    [ValidateRange(1, 10)][int]$Cycles = 3,
    # Width and Height in logical pixels, for screens that are not at 100 %. The layout
    # is then the usual one, but the window has more pixels: compare only runs made at
    # the same scale.
    [switch]$Logical
)
# Real native windows, isolated generated data; never starts Java/Minecraft.
# Catalog explicitly opts into public Modrinth requests. No downloads/installs.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'This profiler requires Windows.' }
$exe = (Resolve-Path -LiteralPath $Executable).Path
if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $PSScriptRoot ('../target/ram-profile-' + [Guid]::NewGuid().ToString('N'))
}
$root = [IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $root) { throw 'OutputDirectory must be new; existing data is never reused.' }
$null = New-Item -ItemType Directory -Path $root
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class NoxmeraMemoryWindow {
    public delegate bool Callback(IntPtr w, IntPtr data);
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback cb, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint process);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w,StringBuilder text,int count);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w,uint msg,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr w,IntPtr after,int x,int y,int width,int height,uint flags);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr w,out Rect rect);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr w,out Rect rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr w);
    [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process,uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    public static IntPtr Find(uint process,string title) {
        IntPtr found=IntPtr.Zero;
        EnumWindows((w,d)=>{uint owner;GetWindowThreadProcessId(w,out owner);
            if(owner==process){var text=new StringBuilder(512);GetWindowText(w,text,text.Capacity);
                if(text.ToString()==title){found=w;return false;}}return true;},IntPtr.Zero);
        return found;
    }
    public static void Click(IntPtr w,int x,int y,bool right=false) {
        var point=new IntPtr((y<<16)|(x&65535));
        PostMessage(w,0x200,IntPtr.Zero,point);
        PostMessage(w,right?0x204u:0x201u,new IntPtr(right?2:1),point);
        PostMessage(w,right?0x205u:0x202u,IntPtr.Zero,point);
    }
    public static void Settings(IntPtr w) {
        Rect rect;GetClientRect(w,out rect);double dpi=GetDpiForWindow(w)/96.0;
        Click(w,(int)(182*dpi),rect.Bottom-(int)(38*dpi));
    }
    public static void RightClickElement(IntPtr w,double x,double y) {
        Rect rect;GetWindowRect(w,out rect);
        Click(w,(int)x-rect.Left,(int)y-rect.Top,true);
    }
}
'@
$priorDpi = [NoxmeraMemoryWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
[IO.File]::WriteAllText((Join-Path $root 'launcher-settings.json'), '{"check_updates":false,"folders":{"downloads":"downloads"}}')
[IO.File]::WriteAllText((Join-Path $root 'native-theme.json'), '{"mode":"dark","language":"english","logo":"color"}')
$instance = Join-Path $root 'instances/Memory Fixture'
$null = New-Item -ItemType Directory -Path $instance
[IO.File]::WriteAllText((Join-Path $instance 'instance.json'), '{"name":"Memory Fixture","version":"1.21.1","group":"ungrouped","loader":"fabric","loaderVersion":"0.16.9"}')
if ($Scenario -eq 'Views') {
    Add-Type -AssemblyName System.Drawing
    Add-Type -AssemblyName System.IO.Compression
    $mods = Join-Path $instance 'mods'
    $null = New-Item -ItemType Directory -Path $mods
    $bitmap = [Drawing.Bitmap]::new(32,32)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    $png = [IO.MemoryStream]::new()
    try {
        $graphics.Clear([Drawing.Color]::CornflowerBlue)
        $bitmap.Save($png,[Drawing.Imaging.ImageFormat]::Png)
        $pixels = $png.ToArray()
    } finally { $graphics.Dispose(); $bitmap.Dispose(); $png.Dispose() }
    for ($i = 0; $i -lt 120; $i++) {
        $path = Join-Path $mods ('fixture-{0:D3}.jar' -f $i)
        $zip = [IO.Compression.ZipArchive]::new([IO.File]::Create($path),[IO.Compression.ZipArchiveMode]::Create)
        try {
            $writer = [IO.StreamWriter]::new($zip.CreateEntry('fabric.mod.json').Open())
            try { $writer.Write(('{"schemaVersion":1,"id":"fixture_' + $i + '","version":"1.0.0","name":"Memory mod ' + $i + '","icon":"icon.png"}')) } finally { $writer.Dispose() }
            $stream = $zip.CreateEntry('icon.png').Open()
            try { $stream.Write($pixels,0,$pixels.Length) } finally { $stream.Dispose() }
        } finally { $zip.Dispose() }
    }
}
if ($Scenario -eq 'Screenshots') {
    Add-Type -AssemblyName System.Drawing
    $screenshots = Join-Path $instance 'screenshots'
    $null = New-Item -ItemType Directory -Path $screenshots
    for ($i = 0; $i -lt 24; $i++) {
        $bitmap = [Drawing.Bitmap]::new(1280,720)
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.Clear([Drawing.Color]::FromArgb(40,(10*$i),200))
            $bitmap.Save((Join-Path $screenshots ('fixture-{0:D2}.png' -f $i)),[Drawing.Imaging.ImageFormat]::Png)
        } finally { $graphics.Dispose(); $bitmap.Dispose() }
    }
}
$previousData = $env:NOXMERA_DATA_DIR
$env:NOXMERA_DATA_DIR = $root
$appProcess = $null
$main = [IntPtr]::Zero
$measurements = [Collections.Generic.List[object]]::new()
function Wait-Window([string]$Title) {
    for ($i = 0; $i -lt 100; $i++) {
        $handle = [NoxmeraMemoryWindow]::Find($appProcess.Id, $Title)
        if ($handle -ne [IntPtr]::Zero) { return $handle }
        if ($appProcess.HasExited) { throw 'Launcher exited early.' }
        Start-Sleep -Milliseconds 100
    }
    throw "Missing own window: $Title"
}
function Find-Name([IntPtr]$Handle, [string]$Name) {
    # AccessKit's first activation returns an empty tree; wait for its native frame.
    for ($attempt = 0; $attempt -lt 50; $attempt++) {
        $element = [Windows.Automation.AutomationElement]::FromHandle($Handle).FindFirst(
            [Windows.Automation.TreeScope]::Descendants,
            [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $Name))
        if ($null -ne $element) { return $element }
        Start-Sleep -Milliseconds 100
    }
    [Windows.Automation.AutomationElement]::FromHandle($Handle).FindAll(
        [Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition) |
        ForEach-Object { $_.Current.Name } | Set-Content -LiteralPath (Join-Path $root 'failed-elements.txt') -Encoding utf8
    throw "Missing native element: $Name"
}
function Click-Name([IntPtr]$Handle, [string]$Name) {
    $element = Find-Name $Handle $Name
    $element.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Measure-Stage([string]$Name) {
    Start-Sleep -Seconds 3
    if ($Name -eq 'idle-start') {
        $bounds = [NoxmeraMemoryWindow+Rect]::new()
        $null = [NoxmeraMemoryWindow]::GetWindowRect($main,[ref]$bounds)
        if ($bounds.Right-$bounds.Left -ne $Width -or $bounds.Bottom-$bounds.Top -ne $Height) {
            throw "The window settled at $($bounds.Right-$bounds.Left)x$($bounds.Bottom-$bounds.Top), not $($Width)x$($Height). With a display scale other than 100 %, use -Logical."
        }
    }
    $rows = @()
    $appProcess.Refresh()
    $cpu = $appProcess.TotalProcessorTime.TotalMilliseconds
    $timer = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $Samples; $i++) {
        Start-Sleep -Milliseconds 500
        $appProcess.Refresh()
        if ($appProcess.HasExited) { throw 'Launcher exited during sampling.' }
        $rows += [ordered]@{private_bytes=$appProcess.PrivateMemorySize64;working_set_bytes=$appProcess.WorkingSet64;handles=$appProcess.HandleCount;threads=$appProcess.Threads.Count}
    }
    $cpu = $appProcess.TotalProcessorTime.TotalMilliseconds - $cpu
    $timer.Stop()
    # WDDM counters are sampled separately, outside the CPU measurement window.
    $gpu = $null
    try {
        $gpuRows = @(Get-CimInstance -ClassName Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -Filter "Name LIKE 'pid_$($appProcess.Id)_%'" | Where-Object { $_.Name -like "pid_$($appProcess.Id)_*" })
        if ($gpuRows.Count) {
            $gpu = [ordered]@{dedicated_bytes=($gpuRows | Measure-Object DedicatedUsage -Sum).Sum;shared_bytes=($gpuRows | Measure-Object SharedUsage -Sum).Sum;committed_bytes=($gpuRows | Measure-Object TotalCommitted -Sum).Sum}
        }
    } catch { Write-Warning 'GPU counters unavailable; no GPU estimate substituted.' }
    $private = @($rows | ForEach-Object { $_.private_bytes } | Sort-Object)
    $working = @($rows | ForEach-Object { $_.working_set_bytes } | Sort-Object)
    $middle = [int][Math]::Floor($Samples/2)
    $privateMedian = $private[$middle]
    $workingMedian = $working[$middle]
    if ($Samples % 2 -eq 0) {
        $privateMedian = ($private[$middle-1] + $privateMedian)/2
        $workingMedian = ($working[$middle-1] + $workingMedian)/2
    }
    $windows = @()
    foreach ($title in @('Noxmera Launcher','Settings','Editor: Memory Fixture')) {
        $handle = [NoxmeraMemoryWindow]::Find($appProcess.Id,$title)
        if ($handle -ne [IntPtr]::Zero) {
            $rect = [NoxmeraMemoryWindow+Rect]::new()
            $null = [NoxmeraMemoryWindow]::GetClientRect($handle,[ref]$rect)
            $windows += [ordered]@{title=$title;client_width=$rect.Right-$rect.Left;client_height=$rect.Bottom-$rect.Top;dpi=[NoxmeraMemoryWindow]::GetDpiForWindow($handle)}
        }
    }
    $entry = [ordered]@{stage=$Name;private_median_bytes=$privateMedian;working_set_median_bytes=$workingMedian;cpu_ms=$cpu;sample_ms=$timer.ElapsedMilliseconds;user_objects=[NoxmeraMemoryWindow]::GetGuiResources($appProcess.Handle,1);gdi_objects=[NoxmeraMemoryWindow]::GetGuiResources($appProcess.Handle,0);windows=$windows;gpu=$gpu;samples=$rows}
    $measurements.Add($entry)
    Write-Host ('{0}: private {1:N2} MiB; working set {2:N2} MiB; CPU {3:N1} ms' -f $Name,($entry.private_median_bytes/1MB),($entry.working_set_median_bytes/1MB),$cpu)
}
function Open-Editor {
    $card = Find-Name $main 'Memory Fixture'
    $rect = $card.Current.BoundingRectangle
    [NoxmeraMemoryWindow]::RightClickElement($main,$rect.X+$rect.Width/2,$rect.Y+$rect.Height/2)
    Start-Sleep -Milliseconds 200
    Click-Name $main 'Edit'
    $editor = Wait-Window 'Editor: Memory Fixture'
    Start-Sleep -Milliseconds 500
    return $editor
}
function Close-OwnWindow([IntPtr]$Handle) {
    $null = [NoxmeraMemoryWindow]::PostMessage($Handle,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 600
}
try {
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    $appProcess = Start-Process -FilePath $exe -WindowStyle Hidden -RedirectStandardOutput (Join-Path $root 'stdout.log') -RedirectStandardError (Join-Path $root 'stderr.log') -PassThru
    $main = Wait-Window 'Noxmera Launcher'
    # GPUI restores its initial placement asynchronously. Resize after that work,
    # then verify actual bounds before collecting any samples.
    Start-Sleep -Seconds 1
    if ($Logical) {
        $scale = [NoxmeraMemoryWindow]::GetDpiForWindow($main) / 96
        $Width = [int][Math]::Round($Width * $scale)
        $Height = [int][Math]::Round($Height * $scale)
    }
    # SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW; never moves the cursor.
    $null = [NoxmeraMemoryWindow]::SetWindowPos($main,[IntPtr]::Zero,30,30,$Width,$Height,0x54)
    $null = [NoxmeraMemoryWindow]::PostMessage($main,6,[IntPtr]1,[IntPtr]::Zero)
    Measure-Stage 'idle-start'
    if ($Scenario -eq 'Views') {
        for ($cycle = 1; $cycle -le $Cycles; $cycle++) {
            [NoxmeraMemoryWindow]::Settings($main)
            $settings = Wait-Window 'Settings'
            Measure-Stage "settings-open-$cycle"
            Close-OwnWindow $settings
            Measure-Stage "settings-closed-$cycle"
        }
        for ($cycle = 1; $cycle -le $Cycles; $cycle++) {
            $editor = Open-Editor
            Click-Name $editor 'Mods'
            $null = Find-Name $editor 'Select Memory mod 0'
            Measure-Stage "editor-open-$cycle"
            Close-OwnWindow $editor
            Measure-Stage "editor-closed-$cycle"
        }
        Click-Name $main 'Skins'
        Measure-Stage 'skins'
        Click-Name $main 'Instances'
        Measure-Stage 'back-from-skins'
        # The other pages of the main window: Global, Import and Sync.
        foreach ($page in @(@('Global instances', 'global'), @('Import', 'import'), @('Sync', 'sync'))) {
            Click-Name $main $page[0]
            Measure-Stage $page[1]
        }
        Click-Name $main 'Instances'
        Measure-Stage 'back-from-pages'
    }
    if ($Scenario -eq 'Screenshots') {
        $editor = Open-Editor
        Measure-Stage 'editor-open'
        Click-Name $editor 'Screenshots'
        # The gallery starts with the newest one.
        $null = Find-Name $editor 'fixture-23.png'
        Measure-Stage 'screenshots'
        Close-OwnWindow $editor
        Measure-Stage 'editor-closed'
    }
    if ($Scenario -eq 'Catalog') {
        Click-Name $main 'Modrinth'
        Start-Sleep -Seconds 5
        Click-Name $main 'Entity Culling'
        Start-Sleep -Seconds 5
        Measure-Stage 'catalog-loaded'
        $null = [NoxmeraMemoryWindow]::PostMessage($main,6,[IntPtr]::Zero,[IntPtr]::Zero)
        Start-Sleep -Seconds 33
        Measure-Stage 'catalog-inactive-33s'
        $null = [NoxmeraMemoryWindow]::PostMessage($main,6,[IntPtr]1,[IntPtr]::Zero)
        Start-Sleep -Seconds 5
        Measure-Stage 'catalog-resumed'
        Click-Name $main 'Instances'
        Measure-Stage 'back-from-catalog'
    }
    if ($Scenario -eq 'CloseMain') {
        # «Close launcher window while playing» against «Minimize»: Settings keeps the
        # process alive the way a running game does, with no Minecraft or account.
        [NoxmeraMemoryWindow]::Settings($main)
        $settings = Wait-Window 'Settings'
        Measure-Stage 'settings-open'
        # WM_SYSCOMMAND SC_MINIMIZE: what «Minimize launcher» leaves while playing.
        $null = [NoxmeraMemoryWindow]::PostMessage($main,0x112,[IntPtr]0xF020,[IntPtr]::Zero)
        Measure-Stage 'main-minimized'
        Close-OwnWindow $main
        if ([NoxmeraMemoryWindow]::Find($appProcess.Id,'Noxmera Launcher') -ne [IntPtr]::Zero) { throw 'The main window did not close.' }
        Measure-Stage 'main-closed'
        $main = $settings
    }
    Close-OwnWindow $main
    if (-not $appProcess.WaitForExit(10000) -or $appProcess.ExitCode -ne 0) { throw 'Launcher did not close normally.' }
    $stderr = (Get-Item -LiteralPath (Join-Path $root 'stderr.log')).Length
    $errors = @(Get-ChildItem -LiteralPath (Join-Path $root 'logs') -Filter 'launcher-*.log' | Select-String -Pattern 'ERROR gpui')
    [ordered]@{executable=$exe;sha256=$hash;scenario=$Scenario;fixture='generated instance; Views includes 120 synthetic mod JARs, Screenshots 24 images; no accounts or Minecraft process';requested_window_pixels=@($Width,$Height);activation='WM_ACTIVATE to own HWND; no explicit foreground/cursor manipulation';metrics='private commit and resident working set; GPU counters separate, may overlap RAM';exit_code=$appProcess.ExitCode;stderr_bytes=$stderr;gpui_error_count=$errors.Count;measurements=$measurements.ToArray()} | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $root 'measurements.json') -Encoding utf8
    Write-Host "Evidence: $root"
    if ($stderr -ne 0 -or $errors.Count) { throw 'Native errors; measurements saved, inspect isolated logs.' }
} finally {
    if ($null -ne $appProcess -and -not $appProcess.HasExited) {
        foreach ($title in @('Editor: Memory Fixture','Settings')) {
            $handle = [NoxmeraMemoryWindow]::Find($appProcess.Id,$title)
            if ($handle -ne [IntPtr]::Zero) { Close-OwnWindow $handle }
        }
        Close-OwnWindow $main
        if (-not $appProcess.WaitForExit(5000)) { Stop-Process -Id $appProcess.Id }
    }
    if ($null -eq $previousData) { Remove-Item Env:NOXMERA_DATA_DIR -ErrorAction SilentlyContinue } else { $env:NOXMERA_DATA_DIR=$previousData }
    $null = [NoxmeraMemoryWindow]::SetThreadDpiAwarenessContext($priorDpi)
}
