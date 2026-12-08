<#
.SYNOPSIS
Cleanly stops and removes SsdGuardianMonitor service and HKCU autostart.
Preserves SQLite history by default unless -PurgeData is passed.
#>
param(
    [switch]$PurgeData,
    [string]$DataDir = (Join-Path $env:ProgramData "SSDGuardian")
)

$ErrorActionPreference = "Stop"
$serviceName = "SsdGuardianMonitor"

reg delete "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v $serviceName /f 2>$null | Out-Null

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if ($isAdmin) {
    $existing = sc.exe query $serviceName 2>$null
    if ($LASTEXITCODE -eq 0) {
        sc.exe stop $serviceName 2>$null | Out-Null
        Start-Sleep -Seconds 2
        sc.exe delete $serviceName | Out-Null
        Write-Host "Removed Windows Service $serviceName."
    } else {
        Write-Host "Windows Service $serviceName is not installed."
    }
} else {
    Write-Warning "Not elevated: skipped SCM service removal (HKCU autostart cleaned if present)."
}

if ($PurgeData) {
    if (Test-Path $DataDir) {
        Remove-Item -Recurse -Force $DataDir
        Write-Host "Purged SQLite data directory: $DataDir"
    }
    $localDir = Join-Path $env:LOCALAPPDATA "SSDGuardian"
    if (Test-Path $localDir) {
        Remove-Item -Recurse -Force $localDir
        Write-Host "Purged local user data directory: $localDir"
    }
} else {
    Write-Host "Preserved SQLite history database in $DataDir."
}
