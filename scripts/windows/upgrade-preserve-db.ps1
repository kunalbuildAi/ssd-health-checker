<#
.SYNOPSIS
Safely upgrades SsdGuardianMonitor binaries while backing up and preserving SQLite WAL history.
#>
param(
    [string]$NewServiceExe = (Join-Path $PSScriptRoot "..\..\target\release\ssd-guardian-service.exe"),
    [string]$InstallDir = (Join-Path $env:ProgramFiles "SSD Guardian"),
    [string]$DataDir = (Join-Path $env:ProgramData "SSDGuardian")
)

$ErrorActionPreference = "Stop"
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    throw "Please run upgrade-preserve-db.ps1 in an elevated Administrator PowerShell prompt."
}

$serviceName = "SsdGuardianMonitor"
$dbPath = Join-Path $DataDir "ssd_guardian.db"
$backupPath = Join-Path $DataDir ("ssd_guardian_pre_upgrade_" + (Get-Date -Format "yyyyMMdd_HHmmss") + ".db")

sc.exe stop $serviceName 2>$null | Out-Null
Start-Sleep -Seconds 2

if (Test-Path $dbPath) {
    Copy-Item -LiteralPath $dbPath -Destination $backupPath -Force
    Write-Host "Backed up SQLite DB to $backupPath"
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$destExe = Join-Path $InstallDir "ssd-guardian-service.exe"
Copy-Item -LiteralPath (Resolve-Path $NewServiceExe).Path -Destination $destExe -Force

sc.exe config $serviceName binPath= "`"$destExe`" --service" | Out-Null
sc.exe start $serviceName | Out-Null
Start-Sleep -Seconds 2
sc.exe query $serviceName
Write-Host "Upgrade complete; existing SQLite database preserved at $dbPath."
