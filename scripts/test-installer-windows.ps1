#requires -Version 7.0
param(
    [Parameter(Mandatory = $true)][string]$PackageDirectory,
    [string]$Compiler = (Join-Path $env:LOCALAPPDATA 'Programs/Inno Setup 7/ISCC.exe')
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Este script requiere Windows.' }
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$package = (Resolve-Path -LiteralPath $PackageDirectory).Path
$fixtureId = 'NoxmeraInstallerTest.' + [Guid]::NewGuid().ToString('N')
$fixtureName = 'Noxmera Installer Test ' + $fixtureId.Substring(21)
$fixtureRoot = [IO.Path]::GetFullPath((Join-Path $repoRoot "target/installer-tests/$fixtureId"))
$targetRoot = [IO.Path]::GetFullPath((Join-Path $repoRoot 'target')) + [IO.Path]::DirectorySeparatorChar
if (-not ([IO.Path]::GetFullPath($fixtureRoot)).StartsWith($targetRoot, [StringComparison]::OrdinalIgnoreCase)) { throw 'Fixture fuera de target.' }
$installDir = Join-Path $fixtureRoot 'installed'
$dataDir = Join-Path $fixtureRoot 'data'
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${fixtureId}_is1"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$fixtureName.lnk"
$desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) "$fixtureName.lnk"
foreach ($path in @($uninstallKey, $shortcut, $desktop)) {
    if (Test-Path -LiteralPath $path) { throw 'La identidad temporal ya existe; no se tocará.' }
}
$null = New-Item -ItemType Directory -Force -Path $dataDir
$sentinels = @('sentinel.keep', 'instances/preserve.keep', 'iconpacks/User/preserve.keep', 'catpacks/User/preserve.keep')
$keepers = @{}
foreach ($relative in $sentinels) {
    $path = Join-Path $dataDir $relative
    $null = New-Item -ItemType Directory -Force -Path (Split-Path $path)
    [IO.File]::WriteAllText($path, "Preserve $relative $fixtureId")
    $keepers[$path] = (Get-FileHash -LiteralPath $path).Hash
}
function Assert-Keepers {
    foreach ($path in $keepers.Keys) {
        if (-not (Test-Path -LiteralPath $path) -or (Get-FileHash -LiteralPath $path).Hash -ne $keepers[$path]) { throw 'Se modificaron datos de la fixture.' }
    }
}
function Normalize-FixturePath([string]$Path) {
    if ($Path.StartsWith('\\?\UNC\')) { $Path = '\\' + $Path.Substring(8) }
    elseif ($Path.StartsWith('\\?\')) { $Path = $Path.Substring(4) }
    return [IO.Path]::GetFullPath($Path).TrimEnd('\')
}
function Invoke-FixtureProcess([string]$Executable, [string[]]$Parameters) {
    $info = [Diagnostics.ProcessStartInfo]::new($Executable)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
    foreach ($argument in $Parameters) { $info.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::Start($info)
    try {
        if (-not $process.WaitForExit(30000)) {
            Stop-Process -Id $process.Id -ErrorAction SilentlyContinue
            throw 'La operación temporal no terminó en 30 segundos.'
        }
        return $process.ExitCode
    } finally { $process.Dispose() }
}
function Compile-Fixture([string]$Version, [string]$Name) {
    & $Compiler '/Qp' "/DPackageDir=$package" "/DRepoRoot=$repoRoot" "/DAppVersion=$Version" "/DNumericVersion=$Version.0" "/DOutputDir=$fixtureRoot" "/DOutputBaseName=$Name" "/DAppId=$fixtureId" "/DAppName=$fixtureName" (Join-Path $repoRoot 'packaging/windows/Noxmera.iss') | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo compilar el instalador temporal.' }
    return Join-Path $fixtureRoot "$Name.exe"
}
function Assert-Payload {
    foreach ($file in Get-ChildItem -LiteralPath $package -File -Recurse) {
        $relative = [IO.Path]::GetRelativePath($package, $file.FullName)
        if ($relative -eq 'README.txt') { continue }
        $installed = Join-Path $installDir $relative
        if (-not (Test-Path -LiteralPath $installed) -or (Get-FileHash -LiteralPath $installed).Hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) { throw "Archivo instalado diferente: $relative" }
    }
    if ((Get-FileHash -LiteralPath (Join-Path $installDir 'README.txt')).Hash -ne (Get-FileHash -LiteralPath (Join-Path $repoRoot 'packaging/windows/README.txt')).Hash) { throw 'README instalado diferente.' }
}
Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class NoxmeraInstallerWindow {
    public delegate bool Callback(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback callback, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr window, StringBuilder title, int size);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);
    public static IntPtr Find(uint process) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((window, data) => {
            uint owner; GetWindowThreadProcessId(window, out owner);
            var title = new StringBuilder(512); GetWindowText(window, title, title.Capacity);
            if (owner == process && title.ToString() == "Noxmera Launcher") { result = window; return false; }
            return true;
        }, IntPtr.Zero);
        return result;
    }
}
'@
$first = Compile-Fixture '0.1.0' 'first'
$next = Compile-Fixture '0.1.1' 'next'
$silent = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOCLOSEAPPLICATIONS', '/NORESTARTAPPLICATIONS')
$appProcess = $null
$installedFixture = $false
try {
    $code = Invoke-FixtureProcess $first ($silent + @("/DIR=$installDir", '/TASKS=', "/LOG=$(Join-Path $fixtureRoot 'install.log')"))
    if ($code -ne 0) { throw "Instalación temporal falló: $code" }
    $installedFixture = $true
    $registered = Get-ItemProperty -LiteralPath $uninstallKey
    $registered | Select-Object DisplayName,DisplayVersion,InstallLocation | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $fixtureRoot 'registration.json')
    if ($registered.DisplayName -ne $fixtureName -or $registered.DisplayVersion -ne '0.1.0' -or (Normalize-FixturePath $registered.InstallLocation) -ne $installDir) { throw 'Registro de instalación incorrecto.' }
    if (-not (Test-Path -LiteralPath $shortcut) -or (Test-Path -LiteralPath $desktop)) { throw 'Accesos iniciales incorrectos.' }
    $shell = New-Object -ComObject WScript.Shell
    $link = $shell.CreateShortcut($shortcut)
    if ((Normalize-FixturePath $link.TargetPath) -ne (Join-Path $installDir 'Noxmera.exe')) { throw 'Destino del acceso de Inicio incorrecto.' }
    Assert-Payload
    Assert-Keepers
    $uninstaller = Join-Path $installDir 'unins000.exe'
    if (-not ([IO.Path]::GetFullPath($uninstaller)).StartsWith(([IO.Path]::GetFullPath($fixtureRoot) + [IO.Path]::DirectorySeparatorChar), [StringComparison]::OrdinalIgnoreCase)) { throw 'Desinstalador fuera de fixture.' }
    $env:NOXMERA_DATA_DIR = $dataDir
    $appProcess = Start-Process -FilePath (Join-Path $installDir 'Noxmera.exe') -WindowStyle Hidden -RedirectStandardOutput (Join-Path $fixtureRoot 'stdout.log') -RedirectStandardError (Join-Path $fixtureRoot 'stderr.log') -PassThru
    Start-Sleep -Seconds 3
    if ($appProcess.HasExited) { throw 'La aplicación instalada no arrancó.' }
    $window = [NoxmeraInstallerWindow]::Find($appProcess.Id)
    if ($window -eq [IntPtr]::Zero) { throw 'No se encontró la ventana temporal.' }
    $mutex = [Threading.Mutex]::OpenExisting('Local\NoxmeraLauncher.Running')
    $mutex.Dispose()
    $blockedInstall = Invoke-FixtureProcess $next ($silent + @("/LOG=$(Join-Path $fixtureRoot 'blocked-install.log')"))
    $blockedUninstall = Invoke-FixtureProcess $uninstaller ($silent + @("/LOG=$(Join-Path $fixtureRoot 'blocked-uninstall.log')"))
    if ($blockedInstall -eq 0 -or $blockedUninstall -eq 0 -or $appProcess.HasExited) { throw 'Instalación/desinstalación no respetó el proceso activo.' }
    if ((Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion -ne '0.1.0') { throw 'La actualización bloqueada modificó la versión.' }
    Assert-Payload
    $null = [NoxmeraInstallerWindow]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    if (-not $appProcess.WaitForExit(10000) -or $appProcess.ExitCode -ne 0) { throw 'La aplicación instalada no cerró normalmente.' }
    if ((Get-Item -LiteralPath (Join-Path $fixtureRoot 'stderr.log')).Length -ne 0) { throw 'La aplicación instalada escribió errores.' }
    $code = Invoke-FixtureProcess $next ($silent + @('/TASKS=desktopicon', "/LOG=$(Join-Path $fixtureRoot 'upgrade.log')"))
    if ($code -ne 0) { throw "Actualización temporal falló: $code" }
    if ((Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion -ne '0.1.1') { throw 'La versión no se actualizó.' }
    if (-not (Test-Path -LiteralPath $desktop)) { throw 'No se creó el acceso opcional de escritorio.' }
    Assert-Payload
    Assert-Keepers
    $code = Invoke-FixtureProcess $uninstaller ($silent + @("/LOG=$(Join-Path $fixtureRoot 'uninstall.log')"))
    if ($code -ne 0) { throw "Desinstalación temporal falló: $code" }
    $installedFixture = $false
    foreach ($path in @($uninstallKey, $shortcut, $desktop, (Join-Path $installDir 'Noxmera.exe'))) {
        if (Test-Path -LiteralPath $path) { throw 'Quedaron componentes instalados de la fixture.' }
    }
    Assert-Keepers
    $result = [ordered]@{ installed = $true; payload_hashes_match = $true; start_menu_shortcut = $true; desktop_optional = $true; upgrade_in_place = $true; blocks_running_app = $true; blocked_install_exit = $blockedInstall; blocked_uninstall_exit = $blockedUninstall; opened_and_closed_normally = $true; uninstalled = $true; data_preserved = $true; fixture = $fixtureRoot }
    $result | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $fixtureRoot 'result.json')
    $result | ConvertTo-Json
} finally {
    if ($appProcess -and -not $appProcess.HasExited) {
        $window = [NoxmeraInstallerWindow]::Find($appProcess.Id)
        if ($window -ne [IntPtr]::Zero) { $null = [NoxmeraInstallerWindow]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
        if (-not $appProcess.WaitForExit(5000)) { Stop-Process -Id $appProcess.Id }
    }
    if ($installedFixture) {
        $uninstaller = Join-Path $installDir 'unins000.exe'
        if (Test-Path -LiteralPath $uninstaller) { $null = Invoke-FixtureProcess $uninstaller $silent }
    }
}
