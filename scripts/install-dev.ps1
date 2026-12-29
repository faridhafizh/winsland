#Requires -Version 5.1
<#
.SYNOPSIS
    Install cepat untuk development: build lalu registrasi loose layout MSIX
    (tanpa membuat sertifikat / file .msix). Membutuhkan Developer Mode aktif.
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [string]$Version = "1.0.0.0"
)

& "$PSScriptRoot\build-msix.ps1" -SkipBuild:$SkipBuild -RegisterOnly -Version $Version
