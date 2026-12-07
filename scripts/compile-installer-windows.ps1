param(
    [Parameter(Mandatory = $true)][string]$PackageDirectory,
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$')][string]$Version,
    [string]$Compiler,
    # Authenticode for Setup and the uninstaller; the payload must already be signed.
    [switch]$Sign
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Este script requiere Windows.' }
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$package = (Resolve-Path -LiteralPath $PackageDirectory).Path
foreach ($required in @('Noxmera.exe', 'LICENSE.txt', 'GPUI_LICENSE.txt', 'Nunito_LICENSE.txt', 'PressStart2P_LICENSE.txt', 'IconAssets', 'CatPackAssets')) {
    if (-not (Test-Path -LiteralPath (Join-Path $package $required))) { throw "Falta $required en el paquete." }
}
if (-not $Compiler) {
    $command = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($command) { $Compiler = $command.Source }
}
if (-not $Compiler) {
    $candidates = foreach ($base in @((Join-Path $env:LOCALAPPDATA 'Programs'), $env:ProgramFiles, ${env:ProgramFiles(x86)})) {
        if ($base) { foreach ($versionName in @('Inno Setup 7', 'Inno Setup 6')) { Join-Path $base "$versionName/ISCC.exe" } }
    }
    $Compiler = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}
if (-not $Compiler) {
    throw 'Falta Inno Setup. Instálalo con winget install --id JRSoftware.InnoSetup.7 -e --scope user o indica -Compiler.'
}
$Compiler = (Resolve-Path -LiteralPath $Compiler).Path
$numericVersion = (($Version -split '-')[0]) + '.0'
$outputDir = Join-Path $repoRoot 'target/release/bundle'
$null = New-Item -ItemType Directory -Force -Path $outputDir
$arguments = @(
    '/Qp', "/DPackageDir=$package", "/DRepoRoot=$repoRoot", "/DAppVersion=$Version",
    "/DNumericVersion=$numericVersion", "/DOutputDir=$outputDir",
    (Join-Path $repoRoot 'packaging/windows/Noxmera.iss')
)
if ($Sign) {
    . "$PSScriptRoot/authenticode-windows.ps1"
    $signing = Get-NoxmeraSigning
    Test-NoxmeraAuthenticode -Path (Join-Path $package 'Noxmera.exe') -Thumbprint $signing.Thumbprint
    $arguments = @((Get-NoxmeraInnoSignToolArgument -Signing $signing), '/DSignToolName=noxmera') + $arguments
}
& $Compiler @arguments
if ($LASTEXITCODE -ne 0) { throw "Inno Setup falló con código $LASTEXITCODE." }
$installer = Join-Path $outputDir "Noxmera-Setup-$Version-windows-x64.exe"
if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) { throw 'No se generó el instalador esperado.' }
if ($Sign) { Test-NoxmeraAuthenticode -Path $installer -Thumbprint $signing.Thumbprint }
Write-Host "Instalador: $installer"
