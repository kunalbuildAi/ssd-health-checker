<#
.SYNOPSIS
Elevated validation script for Priority 1 & 2:
1. Verifies Performance Log Users / service permissions
2. Installs, starts, queries, and stops SsdGuardianMonitor service
3. Runs controlled ETW kernel disk validation experiments (--validate-etw)
#>
param(
    [string]$ServiceExe = (Join-Path $PSScriptRoot "..\..\target\release\ssd-guardian-service.exe"),
    [string]$OutReport = (Join-Path $PSScriptRoot "..\..\etw_validation_report.json")
)

$ErrorActionPreference = "Stop"
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    throw "Run this script from an elevated Administrator PowerShell prompt so kernel ETW and SCM service checks execute with real privileges."
}

$resolvedExe = (Resolve-Path $ServiceExe).Path

Write-Host "=== 1. Running Live Kernel ETW Controlled Experiments ==="
& $resolvedExe --validate-etw | Tee-Object -FilePath $OutReport

Write-Host "`n=== 2. Verifying Windows Service Install, Start, Stop, and Removal ==="
& (Join-Path $PSScriptRoot "install-service.ps1") -ServiceExe $resolvedExe
Start-Sleep -Seconds 3
sc.exe stop SsdGuardianMonitor | Out-Null
Start-Sleep -Seconds 2
sc.exe query SsdGuardianMonitor
& (Join-Path $PSScriptRoot "uninstall-service.ps1")
Write-Host "`nSaved elevated ETW validation report to: $OutReport"
