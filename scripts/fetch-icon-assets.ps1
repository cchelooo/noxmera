# Download only the artwork used by the native UI. No upstream code is executed.
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$iconsRoot = Join-Path $repoRoot 'static/icons'
$null = New-Item -ItemType Directory -Force -Path $iconsRoot
$manifest = [System.Collections.Generic.List[object]]::new()

function Get-IconAsset([string]$Url, [string]$RelativePath, [string]$Change = '') {
    $destination = Join-Path $iconsRoot $RelativePath
    $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination)
    Invoke-WebRequest -Uri $Url -OutFile $destination
    if ($Change -eq 'lucide-stroke') {
        $svgText = [System.IO.File]::ReadAllText($destination)
        if (-not $svgText.Contains('stroke-width="2"')) { throw "Unexpected Lucide stroke: $Url" }
        [System.IO.File]::WriteAllText($destination, $svgText.Replace('stroke-width="2"', 'stroke-width="2.5"'))
    }
    $manifest.Add([pscustomobject]@{
        file = $RelativePath.Replace('\', '/')
        source = $Url
        modification = $Change
        sha256 = (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash.ToLowerInvariant()
    })
}

# Fixed commits are recorded so future builds do not depend on network or moving refs.
$lucideRef = 'f12b0de177fbc2a6795e99be065887e72b237123'
$phosphorRef = '2b75f3ad12b420c9504ef05df8d2564a28f8500e'
$prismRef = '6f5723937f558b06eb6795d16e0994299ba9c040'
$lucideBase = "https://raw.githubusercontent.com/lucide-icons/lucide/$lucideRef"
$phosphorBase = "https://raw.githubusercontent.com/phosphor-icons/core/$phosphorRef"
$prismBase = "https://raw.githubusercontent.com/PrismLauncher/PrismLauncher/$prismRef"

$names = @(
    @('minimize', 'minus', 'minus'),
    @('maximize', 'square', 'square'),
    @('restore', 'copy', 'copy'),
    @('close', 'x', 'x'),
    @('sign-in', 'log-in', 'sign-in'),
    @('sign-out', 'log-out', 'sign-out'),
    @('settings', 'settings', 'gear'),
    @('package', 'box', 'cube'),
    @('arrow-left', 'arrow-left', 'arrow-left'),
    @('arrow-right', 'arrow-right', 'arrow-right'),
    @('chevron-up', 'chevron-up', 'caret-up'),
    @('chevron-down', 'chevron-down', 'caret-down'),
    @('reset', 'rotate-ccw', 'arrow-counter-clockwise'),
    @('trash', 'trash-2', 'trash'),
    @('help', 'circle-help', 'question')
)
foreach ($name in $names) {
    Get-IconAsset "$lucideBase/icons/$($name[1]).svg" "lucide/$($name[0]).svg" 'lucide-stroke'
    Get-IconAsset "$phosphorBase/raw/bold/$($name[2])-bold.svg" "phosphor-bold/$($name[0]).svg"
}
Get-IconAsset "$lucideBase/LICENSE" 'licenses/Lucide.txt'
Get-IconAsset "$phosphorBase/LICENSE" 'licenses/Phosphor.txt'
foreach ($name in @(@('fabric', 'fabricmc'), @('neoforge', 'neoforged'), @('quilt', 'quiltmc'))) {
    Get-IconAsset "$prismBase/launcher/resources/multimc/scalable/instances/$($name[1]).svg" "instances/$($name[0]).svg" 'renamed only'
}
Get-IconAsset "$prismBase/LICENSE" 'licenses/Prism-GPL-3.0.txt'
Get-IconAsset "$prismBase/COPYING.md" 'licenses/Prism-COPYING.md'
Get-IconAsset "$prismBase/launcher/resources/multimc/128x128/instances/forge.png" 'instances/forge.png'

# The actual release window icon comes from Mojang's asset index, not a reconstruction.
$versionManifest = Invoke-RestMethod -Uri 'https://piston-meta.mojang.com/mc/game/version_manifest_v2.json'
$version = $versionManifest.versions | Where-Object { $_.id -eq '1.21.4' } | Select-Object -First 1
$versionInfo = Invoke-RestMethod -Uri $version.url
$assetIndex = Invoke-RestMethod -Uri $versionInfo.assetIndex.url
$iconKey = 'icons/icon_128x128.png'
if ($assetIndex.objects.PSObject.Properties.Name -contains 'icons/release/icon_128x128.png') { $iconKey = 'icons/release/icon_128x128.png' }
$iconHash = $assetIndex.objects.$iconKey.hash
Get-IconAsset "https://resources.download.minecraft.net/$($iconHash.Substring(0, 2))/$iconHash" 'instances/minecraft.png' "unmodified; Minecraft Java 1.21.4 asset $iconKey"
if ((Get-FileHash -LiteralPath (Join-Path $iconsRoot 'instances/minecraft.png') -Algorithm SHA1).Hash.ToLowerInvariant() -ne $iconHash) { throw 'Minecraft icon hash mismatch' }
$manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $iconsRoot 'sources.json') -Encoding utf8
Write-Output "Downloaded $($manifest.Count) assets/notices. Minecraft icon: SHA-1 verified."
