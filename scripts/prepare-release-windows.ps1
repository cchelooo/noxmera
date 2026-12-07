#requires -Version 7.0
param(
    [Parameter(Mandatory = $true)][string]$NotesFile,
    [string]$SigningKey = (Join-Path $env:LOCALAPPDATA 'Noxmera Publisher/update-signing-key.ed25519'),
    [switch]$SkipBuild,
    # Build with Authenticode and require it on Setup and the portable EXE.
    [switch]$Sign
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
Push-Location $repoRoot
try {
    if (-not $SkipBuild) { & "$PSScriptRoot/installer-windows.ps1" -Sign:$Sign }
    . "$PSScriptRoot/windows-common.ps1"
    Initialize-NoxmeraWindows
    $metadata = & cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo leer la versión.' }
    $version = ($metadata.packages | Where-Object name -EQ 'noxmera-native' | Select-Object -First 1).version
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'La publicación estable requiere una versión major.minor.patch.' }
    $installer = Join-Path $repoRoot "target/release/bundle/Noxmera-Setup-$version-windows-x64.exe"
    $portable = Join-Path $repoRoot 'target/release/bundle/Noxmera-windows-x64.zip'
    foreach ($file in @($installer, $portable, $SigningKey, $NotesFile)) {
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "No se encuentra $file" }
    }
    if ((Get-Item -LiteralPath $installer).VersionInfo.ProductVersion.Trim() -ne $version) { throw 'La versión del instalador no coincide con Cargo.' }
    if ($Sign) {
        # The Ed25519 manifest below hashes the Setup, so Authenticode must already be in place.
        . "$PSScriptRoot/authenticode-windows.ps1"
        $signing = Get-NoxmeraSigning
        Test-NoxmeraAuthenticode -Path $installer -Thumbprint $signing.Thumbprint
        Test-NoxmeraAuthenticode -Path (Join-Path $repoRoot 'target/release/noxmera-native.exe') -Thumbprint $signing.Thumbprint
    } else {
        Write-Warning 'Publicación sin Authenticode: SmartScreen y Smart App Control avisarán o bloquearán el Setup.'
    }
    $output = Join-Path $repoRoot "target/release/publish/v$version"
    $null = New-Item -ItemType Directory -Force -Path $output
    Copy-Item -LiteralPath $installer,$portable -Destination $output -Force
    $notes = (Resolve-Path -LiteralPath $NotesFile).Path
    & cargo run --locked -p noxmera-core --features network --example update_publisher -- manifest $SigningKey (Join-Path $output (Split-Path $installer -Leaf)) $version $output $notes
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo firmar la publicación.' }
    $assets = @((Split-Path $installer -Leaf), 'Noxmera-windows-x64.zip', 'noxmera-update.json', 'noxmera-update.sig')
    $checksums = foreach ($name in $assets) { '{0}  {1}' -f (Get-FileHash -LiteralPath (Join-Path $output $name)).Hash.ToLowerInvariant(), $name }
    [IO.File]::WriteAllLines((Join-Path $output 'SHA256SUMS.txt'), $checksums, [Text.UTF8Encoding]::new($false))
    Copy-Item -LiteralPath $notes -Destination (Join-Path $output 'RELEASE_NOTES.md') -Force
    Write-Host "Publicación firmada preparada: $output"
    Write-Host 'La clave privada permanece fuera de los archivos de publicación.'
} finally { Pop-Location }
