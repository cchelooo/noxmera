#requires -Version 7.0
# Compile the current source, create the portable ZIP and package its fresh payload.
# -Sign signs Noxmera.exe, Setup and the uninstaller with Authenticode (see authenticode-windows.ps1).
param([switch]$Sign)
& "$PSScriptRoot/bundle-windows.ps1" -Installer -Sign:$Sign
