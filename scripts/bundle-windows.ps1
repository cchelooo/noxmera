param([switch]$Installer, [switch]$Sign)
. "$PSScriptRoot/windows-common.ps1"
Initialize-NoxmeraWindows
if ($Sign) {
    . "$PSScriptRoot/authenticode-windows.ps1"
    # Fail before compiling if the certificate is missing or unusable.
    $signing = Get-NoxmeraSigning
    Write-Host "Firma Authenticode con: $($signing.Subject)"
}
Push-Location (Join-Path $PSScriptRoot '..')
try {
    Invoke-NoxmeraCargo @('build', '--locked', '-p', 'noxmera-native', '--release', '--target', 'x86_64-pc-windows-msvc')
    # A fresh staging folder avoids mixing files from earlier builds.
    $bundleRoot = Join-Path (Get-Location) 'target/release/bundle'
    $null = New-Item -ItemType Directory -Force -Path $bundleRoot
    $staging = Join-Path $bundleRoot ('windows-' + [Guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $staging
    $package = Join-Path $staging 'Noxmera'
    $null = New-Item -ItemType Directory -Path $package
    Copy-Item -LiteralPath 'target/x86_64-pc-windows-msvc/release/noxmera-native.exe' -Destination (Join-Path $package 'Noxmera.exe')
    # Sign before the ZIP and the installer take their copies.
    if ($Sign) { Invoke-NoxmeraAuthenticode -Signing $signing -Path (Join-Path $package 'Noxmera.exe') }
    $signatureNotes = if ($Sign) { @('Noxmera.exe has an Authenticode signature.', 'Noxmera.exe lleva firma Authenticode.') }
        else { @('This portable package has no Authenticode signature.', 'Este paquete portable no lleva firma Authenticode.') }
    # Noxmera itself is GPL-3.0-only; the license travels with every package.
    Copy-Item -LiteralPath 'LICENSE' -Destination (Join-Path $package 'LICENSE.txt')
    Copy-Item -LiteralPath 'vendor/gpui_platform_windows/LICENSE-APACHE' -Destination (Join-Path $package 'GPUI_LICENSE.txt')
    Copy-Item -LiteralPath 'static/licenses' -Destination (Join-Path $package 'ThirdPartyLicenses') -Recurse
    # Include artwork sources and notices, including the GPL artwork from Prism.
    Copy-Item -LiteralPath 'static/icons' -Destination (Join-Path $package 'IconAssets') -Recurse
    Copy-Item -LiteralPath 'static/catpacks' -Destination (Join-Path $package 'CatPackAssets') -Recurse
    Copy-Item -LiteralPath 'static/fonts/nunito/OFL.txt' -Destination (Join-Path $package 'Nunito_LICENSE.txt')
    Copy-Item -LiteralPath 'static/fonts/press-start-2p/OFL.txt' -Destination (Join-Path $package 'PressStart2P_LICENSE.txt')
    Set-Content -LiteralPath (Join-Path $package 'README.txt') -Encoding UTF8 -Value @"
Noxmera Launcher - Windows x64 (portable)

English
Extract the ZIP and open Noxmera.exe. Java is managed from the launcher.
Accounts, instances and settings are kept in %APPDATA%\Noxmera Launcher, the same
folder the installed version uses. $($signatureNotes[0])

Español
Extrae el ZIP y abre Noxmera.exe. Java se gestiona desde el launcher.
Las cuentas, instancias y ajustes se guardan en %APPDATA%\Noxmera Launcher, la misma
carpeta que usa la versión instalada. $($signatureNotes[1])
"@
    $archive = Join-Path $bundleRoot 'Noxmera-windows-x64.zip'
    Compress-Archive -LiteralPath $package -DestinationPath $archive -Force
    # Keep a single direct launcher executable; installers stay under bundle/.
    Copy-Item -LiteralPath (Join-Path $package 'Noxmera.exe') -Destination 'target/release/noxmera-native.exe' -Force
    Write-Host "Paquete: $archive"
    Write-Host "Ejecutable: $(Join-Path $package 'Noxmera.exe')"
    if ($Installer) {
        $metadata = & cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0) { throw 'No se pudo leer la versión del proyecto.' }
        $version = ($metadata.packages | Where-Object name -EQ 'noxmera-native' | Select-Object -First 1).version
        & "$PSScriptRoot/compile-installer-windows.ps1" -PackageDirectory $package -Version $version -Sign:$Sign
    }
} finally { Pop-Location }
