Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Initialize-NoxmeraWindows {
    if ($env:OS -ne 'Windows_NT') { throw 'Este script requiere Windows.' }
    $cargoBin = Join-Path $env:USERPROFILE '.cargo/bin'
    if (Test-Path -LiteralPath $cargoBin) { $env:PATH = "$cargoBin;$env:PATH" }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'Instala Rust estable MSVC desde https://rustup.rs, con rustfmt y Clippy.'
    }
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (-not (Test-Path -LiteralPath $vswhere)) { throw 'Faltan Visual Studio Build Tools con Desktop development with C++ y Windows SDK.' }
    $installation = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (-not $installation) { throw 'Faltan las herramientas MSVC x64/x86.' }
    $developerCommand = Join-Path $installation 'Common7/Tools/VsDevCmd.bat'
    # Import only this process environment, without changing the user's PATH.
    $environment = & $env:ComSpec /d /c ('call "' + $developerCommand + '" -no_logo -arch=x64 -host_arch=x64 && set')
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo preparar el entorno MSVC.' }
    foreach ($line in $environment) {
        # Some hosts supply both Path and PATH. VsDevCmd writes PATH; a later
        # inherited Path must not replace its compiler/SDK search paths.
        if ($line -match '^([^=]+)=(.*)$' -and $Matches[1] -ine 'PATH') {
            [Environment]::SetEnvironmentVariable($Matches[1], $Matches[2], 'Process')
        }
    }
    $developerPath = $environment | Where-Object { $_ -cmatch '^PATH=' } | Select-Object -First 1
    if (-not $developerPath) { $developerPath = $environment | Where-Object { $_ -imatch '^PATH=' } | Select-Object -First 1 }
    if ($developerPath) { $env:PATH = "$cargoBin;" + $developerPath.Substring(5) }
    if (-not (Get-Command fxc.exe -ErrorAction SilentlyContinue)) { throw 'Falta fxc.exe del Windows SDK, requerido por GPUI release.' }
    & rustc --version
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo ejecutar Rust.' }
    Write-Host 'MSVC y Windows SDK disponibles (x64).'
}

function Invoke-NoxmeraCargo {
    param([Parameter(ValueFromRemainingArguments = $true)][string[]]$CargoArguments)
    & cargo @CargoArguments
    if ($LASTEXITCODE -ne 0) { throw "Cargo falló: cargo $($CargoArguments -join ' ') (código $LASTEXITCODE)." }
}
