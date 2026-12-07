<#
.SYNOPSIS
Copies Noxmera's source code (GPL-3.0) into a local clone of the public repository.

.DESCRIPTION
Only files tracked by Git under the allowed paths are copied, so ignored files such as
services/global/wrangler.jsonc, logs and build products never leave this repository.
Private notes (codex/, docs/, AGENTS.md, CLAUDE.md, the private README.md) are never
copied. Files the previous export left in the destination are removed first; the
destination's own README.md and .git stay. The copy is then scanned for secrets
(gitleaks when installed, plus the release scan's patterns). Nothing is committed or
pushed: review the result in the destination and commit it there.

.EXAMPLE
./scripts/export-public-source.ps1 -Destination ..\noxmera
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string]$Destination
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$destination = (Resolve-Path -LiteralPath $Destination).Path
if (-not (Test-Path -LiteralPath (Join-Path $destination '.git'))) {
    throw "The destination is not a Git clone: $destination"
}
if ($destination.TrimEnd('\', '/') -eq $root.TrimEnd('\', '/')) {
    throw 'The destination must be the public repository, not this one.'
}

# Source code only. Never: codex/, docs/, AGENTS.md, CLAUDE.md, README.md, .vscode/.
$allowed = @(
    '^crates/', '^services/global/', '^scripts/', '^packaging/', '^assets/', '^static/',
    '^vendor/', '^licenses/', '^\.cargo/', '^\.github/',
    '^Cargo\.(toml|lock)$', '^rust-toolchain\.toml$', '^\.gitattributes$', '^\.gitignore$',
    '^LICENSE$', '^\.gitleaks\.toml$'
)
$blocked = @(
    '^services/global/wrangler\.jsonc$',
    # Tools for the private reports in docs/.
    '^scripts/docs-(index|check-links)\.mjs$'
)

Push-Location $root
try {
    $files = @(& git ls-files) | Where-Object {
        $path = $_
        ($allowed | Where-Object { $path -match $_ }) -and -not ($blocked | Where-Object { $path -match $_ })
    }
    if ($LASTEXITCODE -ne 0 -or $files.Count -eq 0) { throw 'Could not list the tracked source files.' }
} finally {
    Pop-Location
}

# Clear what a previous export left, keeping the public README and Git data.
Push-Location $destination
try {
    $previous = @(& git ls-files) | Where-Object { $_ -ne 'README.md' }
} finally {
    Pop-Location
}
foreach ($path in $previous) {
    $target = Join-Path $destination $path
    if (Test-Path -LiteralPath $target) { Remove-Item -LiteralPath $target -Force }
}

foreach ($path in $files) {
    $target = Join-Path $destination $path
    $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target)
    Copy-Item -LiteralPath (Join-Path $root $path) -Destination $target -Force
}

# Secret scan of the exported tree.
$findings = @()
foreach ($path in $files) {
    $item = Get-Item -LiteralPath (Join-Path $destination $path)
    if ($item.Extension -in @('.rs', '.md', '.json', '.jsonc', '.toml', '.ps1', '.mjs', '.js', '.iss', '.txt', '.yml', '.yaml', '.py', '.sh', '.sql')) {
        $text = [IO.File]::ReadAllText($item.FullName)
        if ($text -match 'github_pat_[A-Za-z0-9_]{30,}|gh[pousr]_[A-Za-z0-9]{25,}|-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----|eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}') {
            $findings += $path
        }
    }
}
$gitleaks = Get-Command gitleaks -ErrorAction SilentlyContinue
if ($gitleaks) {
    & $gitleaks.Source dir $destination --no-banner --redact --config (Join-Path $root '.gitleaks.toml')
    if ($LASTEXITCODE -ne 0) { $findings += 'gitleaks reported findings' }
} else {
    Write-Warning 'gitleaks is not installed: only the built-in patterns were checked.'
}
if ($findings.Count) {
    throw "Review before committing: $($findings -join ', ')"
}
Write-Host "Exported $($files.Count) files to $destination (removed $($previous.Count) from the previous export). Review, then commit there."
