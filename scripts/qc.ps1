[CmdletBinding()]
param(
    [switch]$Build,
    [switch]$SkipFmt
)

$ErrorActionPreference = "Stop"

function Write-Section([string]$Title) {
    Write-Host ""
    Write-Host "=== $Title ===" -ForegroundColor Cyan
}

function Find-RcExe {
    $existing = Get-Command rc.exe -ErrorAction SilentlyContinue
    if ($existing) {
        return $existing.Source
    }
    $kitsRoot = "C:\Program Files (x86)\Windows Kits\10\bin"
    if (-not (Test-Path $kitsRoot)) {
        return $null
    }
    $found = Get-ChildItem -Path (Join-Path $kitsRoot "*\x64\rc.exe") -ErrorAction SilentlyContinue |
        Sort-Object FullName -Descending |
        Select-Object -First 1
    if ($found) {
        $dir = Split-Path -Parent $found.FullName
        $env:PATH = "$dir;$env:PATH"
        return $found.FullName
    }
    return $null
}

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Push-Location $RepoRoot

$results = New-Object System.Collections.Generic.List[object]

function Invoke-Step {
    param(
        [string]$Name,
        [scriptblock]$Action
    )
    Write-Section $Name
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $global:LASTEXITCODE = 0
    $ok = $true
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & $Action | Out-Host
        if ($LASTEXITCODE -ne 0) {
            $ok = $false
        }
    } catch {
        Write-Host $_.Exception.Message -ForegroundColor Red
        $ok = $false
    } finally {
        $ErrorActionPreference = $prevEap
    }
    $sw.Stop()
    $status = if ($ok) { "PASS" } else { "FAIL" }
    $color = if ($ok) { "Green" } else { "Red" }
    Write-Host ("[{0}] {1} ({2:N1}s)" -f $status, $Name, $sw.Elapsed.TotalSeconds) -ForegroundColor $color
    $results.Add([PSCustomObject]@{
        Step    = $Name
        Status  = $status
        Seconds = [Math]::Round($sw.Elapsed.TotalSeconds, 1)
    })
    return $ok
}

try {
    Write-Section "Environment Check (rc.exe)"
    $rcPath = Find-RcExe
    if ($rcPath) {
        Write-Host "Using rc.exe: $rcPath" -ForegroundColor Green
    } else {
        Write-Warning "rc.exe not found in PATH or C:\Program Files (x86)\Windows Kits\10\bin\*\x64"
    }

    $allOk = $true

    if ($SkipFmt) {
        Write-Section "cargo fmt --check (skipped via -SkipFmt)"
        $results.Add([PSCustomObject]@{ Step = "cargo fmt --check (workspace)"; Status = "SKIP"; Seconds = 0 })
        $results.Add([PSCustomObject]@{ Step = "cargo fmt --check (src-tauri)"; Status = "SKIP"; Seconds = 0 })
    } else {
        if (-not (Invoke-Step "cargo fmt --check (workspace)" { cargo fmt --all -- --check })) { $allOk = $false }
        if (-not (Invoke-Step "cargo fmt --check (src-tauri)" { cargo fmt --manifest-path src-tauri/Cargo.toml -- --check })) { $allOk = $false }
    }

    if (-not (Invoke-Step "tsc --noEmit" { npx tsc --noEmit })) { $allOk = $false }
    if (-not (Invoke-Step "next build" { npm run build })) { $allOk = $false }

    if (-not (Invoke-Step "cargo clippy (workspace)" { cargo clippy --workspace --all-targets })) { $allOk = $false }
    if (-not (Invoke-Step "cargo clippy (src-tauri)" { cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets })) { $allOk = $false }

    if (-not (Invoke-Step "cargo test (workspace)" { cargo test --workspace })) { $allOk = $false }
    if (-not (Invoke-Step "cargo test (src-tauri)" { cargo test --manifest-path src-tauri/Cargo.toml })) { $allOk = $false }

    if ($Build) {
        if (-not $allOk) {
            Write-Host ""
            Write-Host "Skipping tauri build because one or more QC gates failed." -ForegroundColor Red
        } else {
            $buildOk = Invoke-Step "Kill x1t-hub.exe + tauri build" {
                $procs = Get-Process -Name "x1t-hub" -ErrorAction SilentlyContinue
                if ($procs) {
                    Write-Host "Stopping running x1t-hub.exe process(es)..." -ForegroundColor Yellow
                    $procs | Stop-Process -Force -ErrorAction SilentlyContinue
                    Start-Sleep -Milliseconds 800
                }
                npm run tauri build
            }
            if (-not $buildOk) { $allOk = $false }
        }
    }

    Write-Section "QC Summary"
    $results | Format-Table -AutoSize | Out-String | Write-Host

    if (-not $allOk) {
        exit 1
    }
    exit 0
}
finally {
    Pop-Location
}
