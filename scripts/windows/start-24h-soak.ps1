<#
.SYNOPSIS
Launches the real 24-hour wall-clock stability soak test (Priority 3).
#>
param(
    [int]$Hours = 24,
    [string]$ServiceExe = (Join-Path $PSScriptRoot "..\..\target\release\ssd-guardian-service.exe"),
    [string]$OutCsv = (Join-Path $env:LOCALAPPDATA "SSDGuardian\soak_24h_metrics.csv"),
    [string]$DbPath = (Join-Path $env:LOCALAPPDATA "SSDGuardian\soak_24h.db")
)

$resolvedExe = (Resolve-Path $ServiceExe).Path
Write-Host "Starting real ${Hours}-hour soak monitor..."
Write-Host "Metrics CSV: $OutCsv"
Write-Host "SQLite WAL DB: $DbPath"
& $resolvedExe --soak-monitor --hours $Hours --interval 60 --db $DbPath --out $OutCsv
