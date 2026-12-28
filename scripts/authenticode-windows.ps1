# Authenticode (Windows code signing) for Noxmera.exe and the installer.
# Not the updater's Ed25519 signature: this is the one SmartScreen and Smart App
# Control read. The certificate stays in the user's store (token, SimplySign/eSigner
# or an imported PFX); only its thumbprint is used here.
#
#   NOXMERA_SIGN_CERT_SHA1      SHA-1 thumbprint of the certificate in Cert:\CurrentUser\My (required).
#   NOXMERA_SIGN_TIMESTAMP_URL  RFC 3161 server (http://timestamp.digicert.com by default).
#   NOXMERA_SIGN_ALLOW_UNTRUSTED=1  Only for tests with self-signed certificates.

$script:NoxmeraSignDescription = 'Noxmera Launcher'

function Find-NoxmeraSignTool {
    $command = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $found = Get-ChildItem -LiteralPath $kits -Directory -ErrorAction SilentlyContinue |
        Sort-Object { try { [version]$_.Name } catch { [version]'0.0' } } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64/signtool.exe' } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (-not $found) { throw 'Falta signtool.exe (Windows SDK). Instala el SDK con las Build Tools de Visual Studio.' }
    return $found
}

function Get-NoxmeraSigning {
    $thumbprint = ($env:NOXMERA_SIGN_CERT_SHA1 -replace '[^0-9A-Fa-f]', '').ToUpperInvariant()
    if (-not $thumbprint) { throw 'Define NOXMERA_SIGN_CERT_SHA1 con la huella del certificado de firma de código.' }
    $certificate = Get-ChildItem -LiteralPath "Cert:\CurrentUser\My\$thumbprint" -ErrorAction SilentlyContinue
    if (-not $certificate) { throw "No está el certificado $thumbprint en Cert:\CurrentUser\My." }
    if (-not $certificate.HasPrivateKey) { throw 'El certificado no tiene clave privada accesible (¿token o SimplySign desconectado?).' }
    $codeSigning = '1.3.6.1.5.5.7.3.3'
    if ($certificate.EnhancedKeyUsageList.ObjectId -notcontains $codeSigning) { throw 'El certificado no es de firma de código.' }
    if ($certificate.NotAfter -lt (Get-Date)) { throw "El certificado caducó el $($certificate.NotAfter)." }
    $timestamp = if ($env:NOXMERA_SIGN_TIMESTAMP_URL) { $env:NOXMERA_SIGN_TIMESTAMP_URL } else { 'http://timestamp.digicert.com' }
    [pscustomobject]@{
        SignTool     = Find-NoxmeraSignTool
        Thumbprint   = $thumbprint
        Subject      = $certificate.Subject
        TimestampUrl = $timestamp
    }
}

function Test-NoxmeraAuthenticode {
    param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Thumbprint)
    $signature = Get-AuthenticodeSignature -LiteralPath $Path
    if (-not $signature.SignerCertificate) { throw "Sin firma Authenticode: $Path" }
    if ($signature.SignerCertificate.Thumbprint -ne $Thumbprint) { throw "Firmado con otro certificado: $Path" }
    if (-not $signature.TimeStamperCertificate) { throw "Firma sin sello de tiempo: $Path" }
    if ($signature.Status -ne 'Valid' -and $env:NOXMERA_SIGN_ALLOW_UNTRUSTED -ne '1') {
        throw "Firma no válida ($($signature.Status)): $Path"
    }
}

function Invoke-NoxmeraAuthenticode {
    param([Parameter(Mandatory = $true)]$Signing, [Parameter(Mandatory = $true)][string]$Path)
    & $Signing.SignTool sign /sha1 $Signing.Thumbprint /fd SHA256 /tr $Signing.TimestampUrl /td SHA256 /d $script:NoxmeraSignDescription $Path
    if ($LASTEXITCODE -ne 0) { throw "signtool falló ($LASTEXITCODE) con $Path" }
    Test-NoxmeraAuthenticode -Path $Path -Thumbprint $Signing.Thumbprint
    Write-Host "Firmado (Authenticode): $Path"
}

# ISCC's /S argument, which Inno signs Setup and the uninstaller with ($q = quote, $f = file).
function Get-NoxmeraInnoSignToolArgument {
    param([Parameter(Mandatory = $true)]$Signing)
    $command = '$q{0}$q sign /sha1 {1} /fd SHA256 /tr {2} /td SHA256 /d $q{3}$q $f' -f $Signing.SignTool, $Signing.Thumbprint, $Signing.TimestampUrl, $script:NoxmeraSignDescription
    "/Snoxmera=$command"
}
