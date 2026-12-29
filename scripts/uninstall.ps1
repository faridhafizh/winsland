#Requires -Version 5.1
<#
.SYNOPSIS
    Uninstall paket MSIX Winsland.
#>
[CmdletBinding()]
param()

$PackageName = "Winsland.Dev"

& powershell.exe -NoProfile -ExecutionPolicy Bypass -Command @"
`$ErrorActionPreference = 'Stop'
Get-Process -Name 'winsland' -ErrorAction SilentlyContinue | Stop-Process -Force
`$pkg = Get-AppxPackage -Name '$PackageName' -ErrorAction SilentlyContinue
if (`$pkg) {
    `$pkg | Remove-AppxPackage
    Write-Host 'OK: paket $PackageName sudah di-uninstall.'
} else {
    Write-Host 'Paket $PackageName tidak terpasang.'
}
"@
if ($LASTEXITCODE -ne 0) { throw "Uninstall gagal (exit $LASTEXITCODE)." }
