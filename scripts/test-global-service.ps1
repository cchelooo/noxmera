[CmdletBinding()]
param([string]$Node = 'node', [switch]$RustFixture)
$ErrorActionPreference = 'Stop'
$nodeExecutable = (Get-Command $Node -ErrorAction Stop).Source
$projectRoot = Split-Path -Parent $PSScriptRoot
Push-Location $projectRoot
$previousNode = $env:NOXMERA_GLOBAL_TEST_NODE
try {
    & $nodeExecutable --test services/global/tests/worker.test.mjs
    if ($LASTEXITCODE -ne 0) { throw 'Fallaron las pruebas del servicio Global.' }
    if ($RustFixture) {
        . "$PSScriptRoot/windows-common.ps1"
        Initialize-NoxmeraWindows
        $env:NOXMERA_GLOBAL_TEST_NODE = $nodeExecutable
        Invoke-NoxmeraCargo @('test', '--locked', '-p', 'noxmera-core', '--features', 'network', 'global::tests::worker_', '--', '--ignored')
        foreach ($case in @('bounded_pipeline_overlaps_two_batches_and_falls_back_to_one','cancellation_drops_both_uploads_and_never_completes_publication')) {
            Invoke-NoxmeraCargo @('test', '--locked', '-p', 'noxmera-core', '--features', 'network', $case, '--', '--ignored')
        }
    }
} finally {
    $env:NOXMERA_GLOBAL_TEST_NODE = $previousNode
    Pop-Location
}
