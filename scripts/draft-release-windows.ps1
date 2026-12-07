#requires -Version 7.0
param([Parameter(Mandatory = $true)][string]$ReleaseDirectory, [string]$GitHubCli)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$directory = (Resolve-Path -LiteralPath $ReleaseDirectory).Path
$manifest = Get-Content -LiteralPath (Join-Path $directory 'noxmera-update.json') -Raw | ConvertFrom-Json
$version = $manifest.version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Versión estable no válida.' }
$assets = @("Noxmera-Setup-$version-windows-x64.exe", 'Noxmera-windows-x64.zip', 'noxmera-update.json', 'noxmera-update.sig', 'SHA256SUMS.txt')
foreach ($name in $assets) { if (-not (Test-Path -LiteralPath (Join-Path $directory $name) -PathType Leaf)) { throw "Falta $name" } }
if (-not $GitHubCli) { $GitHubCli = (Get-Command gh -ErrorAction Stop).Source }
$repository = 'cchelooo/noxmera'
$private = & $GitHubCli api "repos/$repository" --jq .private
if ($LASTEXITCODE -ne 0 -or $private -ne 'false') { throw 'No se pudo comprobar el repositorio público de descargas.' }
$upload = $assets | ForEach-Object { Join-Path $directory $_ }
& $GitHubCli release create "v$version" --repo $repository --draft --title "Noxmera Launcher $version" --notes-file (Join-Path $directory 'RELEASE_NOTES.md') @upload
if ($LASTEXITCODE -ne 0) { throw 'No se pudo crear el borrador; no se reemplazan versiones existentes.' }
$result = & $GitHubCli release view "v$version" --repo $repository --json url,isDraft,tagName,assets
if ($LASTEXITCODE -ne 0) { throw 'No se pudo comprobar el borrador.' }
$state = $result | ConvertFrom-Json
if (-not $state.isDraft -or $state.assets.Count -ne $assets.Count) { throw 'El borrador no coincide con los archivos previstos.' }
$result | Set-Content -Encoding utf8 (Join-Path $directory 'draft-result.json')
Write-Host "Borrador listo para revisar: $($state.url)"
