# Prepares public deployment settings locally. Never connects to an account.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$PublisherUuid,
    [Parameter(Mandatory)][string]$DatabaseId,
    [string]$Repository = 'cchelooo/noxmera',
    [string]$Branch = 'main',
    [string]$WorkerName = 'noxmera-global',
    [string]$R2Bucket,
    [ValidateRange(1,8)][int]$ParallelUploads = 1,
    # Run the Worker beside D1/R2 (both ENAM) instead of beside each client.
    # 'none' removes it. Omitted: keep the existing value for the same target.
    [string]$PlacementRegion
)
$ErrorActionPreference = 'Stop'
$publisher = $PublisherUuid.Replace('-', '').ToLowerInvariant()
if ($publisher -notmatch '^[a-f0-9]{32}$') { throw 'PublisherUuid debe ser el UUID de Minecraft.' }
if ($DatabaseId -notmatch '^[a-fA-F0-9]{8}(-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}$') { throw 'DatabaseId debe ser el ID de la base D1 creada en Cloudflare.' }
if ($Repository -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$') { throw 'Repository debe tener formato owner/repository.' }
if ($WorkerName -notmatch '^[a-z0-9][a-z0-9-]{0,62}$') { throw 'WorkerName no es válido.' }
if ([string]::IsNullOrWhiteSpace($Branch) -or $Branch.Length -gt 255 -or $Branch -match '[\x00-\x1f]') { throw 'Branch no es válido.' }
$projectRoot = Split-Path -Parent $PSScriptRoot
$serviceRoot = Join-Path $projectRoot 'services/global'
$destination = Join-Path $serviceRoot 'wrangler.jsonc'
if (Test-Path -LiteralPath $destination) {
    $previous = Get-Content -LiteralPath $destination -Raw | ConvertFrom-Json
    $sameTarget = $previous.name -eq $WorkerName -and $previous.d1_databases[0].database_id -eq $DatabaseId
    if (-not $PSBoundParameters.ContainsKey('ParallelUploads') -and $sameTarget -and $previous.vars.GLOBAL_UPLOAD_SLOTS -match '^[1-8]$') {$ParallelUploads = [int]$previous.vars.GLOBAL_UPLOAD_SLOTS}
    if (-not $PSBoundParameters.ContainsKey('PlacementRegion') -and $sameTarget -and $previous.PSObject.Properties.Name -contains 'placement') {$PlacementRegion = $previous.placement.region}
    if (-not $R2Bucket -and $previous.vars.GLOBAL_STORAGE -eq 'r2') {
        if ($previous.name -ne $WorkerName -or $previous.d1_databases[0].database_id -ne $DatabaseId) {throw 'La configuración existente usa R2; indica -R2Bucket al cambiar su destino.'}
        $R2Bucket = ($previous.r2_buckets | Where-Object binding -EQ 'GLOBAL_BUCKET').bucket_name
        if (-not $R2Bucket) {throw 'La configuración existente de R2 está incompleta.'}
    }
}
if ($R2Bucket -and ($R2Bucket -notmatch '^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$')) {throw 'R2Bucket no es válido.'}
if ($ParallelUploads -gt 1 -and -not $R2Bucket) {throw 'Varias subidas requieren R2 y Workers Paid.'}
$config = [ordered]@{
    name = $WorkerName
    main = 'src/worker.mjs'
    compatibility_date = '2026-11-01'
    workers_dev = $true
    triggers = [ordered]@{ crons = @('*/5 * * * *') }
    vars = [ordered]@{ GITHUB_REPOSITORY = $Repository; GITHUB_BRANCH = $Branch; PUBLISHER_UUID = $publisher }
    d1_databases = @([ordered]@{ binding = 'DB'; database_name = 'noxmera-global'; database_id = $DatabaseId })
}
if ($R2Bucket) {
    $config.vars.GLOBAL_STORAGE = 'r2'
    $config.r2_buckets = @([ordered]@{binding='GLOBAL_BUCKET';bucket_name=$R2Bucket})
}
if ($ParallelUploads -gt 1) {
    $config.vars.GLOBAL_UPLOAD_SLOTS = [string]$ParallelUploads
    $config.limits = [ordered]@{cpu_ms=1000}
}
if ($PlacementRegion -and $PlacementRegion -ne 'none') {
    if ($PlacementRegion -notmatch '^(aws|gcp|azure):[a-z0-9-]{2,40}$') {throw 'PlacementRegion debe tener formato proveedor:región, por ejemplo aws:us-east-1.'}
    $config.placement = [ordered]@{region=$PlacementRegion}
}
# This ignored file contains public identifiers only, never tokens.
[IO.File]::WriteAllText($destination, ($config | ConvertTo-Json -Depth 6) + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
Write-Host "Configuración local preparada: $destination"
Write-Host 'No se ha desplegado ni conectado ninguna cuenta. Sigue services/global/README.md para activarlo.'
