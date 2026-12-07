#requires -Version 7.0
# Compile the current source, create the portable ZIP and package its fresh payload.
# -Sign firma Noxmera.exe, Setup y desinstalador con Authenticode (ver authenticode-windows.ps1).
param([switch]$Sign)
& "$PSScriptRoot/bundle-windows.ps1" -Installer -Sign:$Sign
