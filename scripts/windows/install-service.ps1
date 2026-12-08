<#
.SYNOPSIS
Installs SSD Guardian's background monitoring Windows Service (SsdGuardianMonitor)
with crash recovery, firewall-free Named Pipe IPC, and upgrade-safe SQLite storage.
Must be run in an elevated Administrator PowerShell prompt.
#>
param(
    [string]$ServiceExe = (Join-Path $PSScriptRoot "..\..\target\release\ssd-guardian-service.exe"),
    [string]$DataDir = (Join-Path $env:ProgramData "SSDGuardian"),
    [switch]$UseLocalServiceAccount
)

$ErrorActionPreference = "Stop"
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    throw "Please run this script from an elevated Administrator PowerShell prompt."
}

$resolvedExe = (Resolve-Path $ServiceExe).Path
New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
$dbPath = Join-Path $DataDir "ssd_guardian.db"

$serviceName = "SsdGuardianMonitor"
$existing = sc.exe query $serviceName 2>$null
if ($LASTEXITCODE -eq 0) {
    Write-Host "Stopping existing $serviceName service..."
    sc.exe stop $serviceName | Out-Null
    Start-Sleep -Seconds 2
    sc.exe delete $serviceName | Out-Null
    Start-Sleep -Seconds 1
}

if ($UseLocalServiceAccount) {
    # Least-privilege service account + Performance Log Users for EnableTraceEx2 ETW
    net localgroup "Performance Log Users" "NT AUTHORITY\LocalService" /add 2>$null | Out-Null
    sc.exe create $serviceName binPath= "`"$resolvedExe`" --service" obj= "NT AUTHORITY\LocalService" start= auto DisplayName= "SSD Guardian Background Monitor" | Out-Null
} else {
    # LocalSystem has sanctioned access to dedicated SystemLogger ETW + PhysicalDrive IOCTLs
    sc.exe create $serviceName binPath= "`"$resolvedExe`" --service" start= auto DisplayName= "SSD Guardian Background Monitor" | Out-Null
}

if ($LASTEXITCODE -ne 0) { throw "sc.exe create failed." }

sc.exe description $serviceName "Monitors NVMe SSD health, SMART counters, and disk I/O with SQLite WAL persistence over local Named Pipe IPC." | Out-Null
# Automatic crash recovery: restart after 5s, 10s, 30s; reset failure count after 24h
sc.exe failure $serviceName reset= 86400 actions= restart/5000/restart/10000/restart/30000 | Out-Null
sc.exe failureflag $serviceName 1 | Out-Null

# Persist service DB path in ProgramData so upgrades preserve SQLite WAL history
$regPath = "HKLM:\SYSTEM\CurrentControlSet\Services\$serviceName"
Set-ItemProperty -Path $regPath -Name "Environment" -Type MultiString -Value @(
    "SSD_GUARDIAN_DB_PATH=$dbPath",
    "SSD_GUARDIAN_POLL_SECS=5",
    "SSD_GUARDIAN_FLUSH_SECS=60"
)

Write-Host "Starting $serviceName..."
sc.exe start $serviceName | Out-Null
Start-Sleep -Seconds 2
sc.exe query $serviceName
Write-Host "Installed cleanly. SQLite DB preserved at: $dbPath"
