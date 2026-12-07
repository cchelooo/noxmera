# Manual artwork maintenance. Builds and app startup never download Cat Packs.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$assetRoot = Join-Path $repoRoot 'static/catpacks'
$null = New-Item -ItemType Directory -Force -Path $assetRoot
$prismRef = '6f5723937f558b06eb6795d16e0994299ba9c040'
$prismBase = "https://raw.githubusercontent.com/PrismLauncher/PrismLauncher/$prismRef"
$manifest = [System.Collections.Generic.List[object]]::new()
function Get-CatAsset([string]$Url, [string]$File, [string]$License) {
    $path = Join-Path $assetRoot $File
    Invoke-WebRequest -Uri $Url -OutFile $path
    $manifest.Add([pscustomobject]@{
        file = $File
        source = $Url
        license = $License
        modification = 'unmodified'
        sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    })
}
foreach ($cat in @('kitteh', 'rory', 'rory-flat', 'teawie')) {
    $license = if ($cat -eq 'teawie') { 'CC-BY-SA-4.0; SympathyTea, 2023' } else { 'Prism repository artwork; see GPL-3.0.txt and COPYING.md' }
    foreach ($suffix in @('', '-bday', '-spooky', '-xmas')) {
        $file = "$cat$suffix.png"
        Get-CatAsset "$prismBase/launcher/resources/backgrounds/$file" $file $license
    }
}
Get-CatAsset "$prismBase/launcher/resources/backgrounds/backgrounds.qrc" 'backgrounds.qrc' 'Upstream artwork notices'
Get-CatAsset "$prismBase/LICENSE" 'GPL-3.0.txt' 'GPL-3.0-only'
Get-CatAsset "$prismBase/COPYING.md" 'COPYING.md' 'Upstream notices'
Get-CatAsset 'https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt' 'CC-BY-SA-4.0.txt' 'CC-BY-SA-4.0'
$manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $assetRoot 'sources.json') -Encoding utf8
Write-Output "Downloaded $($manifest.Count) Cat Pack assets/notices."
