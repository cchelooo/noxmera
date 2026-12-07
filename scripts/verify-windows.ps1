. "$PSScriptRoot/windows-common.ps1"
Initialize-NoxmeraWindows
Push-Location (Join-Path $PSScriptRoot '..')
try {
    Invoke-NoxmeraCargo @('fmt', '--all', '--', '--check')
    Invoke-NoxmeraCargo @('clippy', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings')
    Invoke-NoxmeraCargo @('test', '--locked', '--workspace')
    Invoke-NoxmeraCargo @('test', '--locked', '-p', 'noxmera-core', '--no-default-features')
    $parseErrors = $null
    Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.ps1' | ForEach-Object {
        $null = [System.Management.Automation.Language.Parser]::ParseFile($_.FullName, [ref]$null, [ref]$parseErrors)
        if ($parseErrors) { throw ($parseErrors | Out-String) }
    }
    & git diff --check
    if ($LASTEXITCODE -ne 0) { throw 'git diff --check falló.' }
} finally { Pop-Location }
