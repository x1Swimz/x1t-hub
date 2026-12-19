<#
.SYNOPSIS
    Automated Benchmark Runner for x1t-hub (Python sidecars vs Rust --release).
    Enforces Parity Gate first, then runs 3 warmup + 15 timed iterations per scenario.
#>
[CmdletBinding()]
param(
    [string]$PythonCli = "",
    [string]$PythonVenv = "",
    [string]$PythonCliScript = "",
    [string]$PythonUdExe = "",
    [string]$RustCli = "",
    [string]$RustUdExe = "",
    [string]$FfmpegDir = "",
    [string]$FixturesDir = "",
    [string]$ResultsPath = "",
    [int]$Warmup = 3,
    [int]$Iterations = 15,
    [switch]$SkipParityGate
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path $PSScriptRoot -Parent
$parentRoot = Split-Path $repoRoot -Parent
if (-not $PythonCli) { $PythonCli = Join-Path $repoRoot "sidecars\x1t-cli\x1t-cli.exe" }
if (-not $PythonVenv) {
    $PythonVenv = if ($env:PYTHON_VENV) { $env:PYTHON_VENV } else { Join-Path $parentRoot "fps-patcher-studio\.venv\Scripts\python.exe" }
}
if (-not $PythonCliScript) { $PythonCliScript = Join-Path $repoRoot "engine\x1t_cli.py" }
if (-not $PythonUdExe) { $PythonUdExe = Join-Path $repoRoot "sidecars\ud-engine\backend-engine.exe" }
if (-not $FfmpegDir) { $FfmpegDir = Join-Path $repoRoot "sidecars\bin" }
if (-not $RustCli) { $RustCli = Join-Path $repoRoot "target\release\x1t-cli.exe" }
if (-not $RustUdExe) { $RustUdExe = Join-Path $repoRoot "target\release\x1t-ud.exe" }
if (-not $FixturesDir) { $FixturesDir = Join-Path $PSScriptRoot "fixtures" }
if (-not $ResultsPath) { $ResultsPath = Join-Path $PSScriptRoot "results.json" }

if (-not $SkipParityGate) {
    Write-Host "=== Step 0: Enforcing Parity Gate ==="
    & (Join-Path $PSScriptRoot "parity-gate.ps1") `
        -PythonCli $PythonCli `
        -PythonVenv $PythonVenv `
        -PythonCliScript $PythonCliScript `
        -RustCli $RustCli `
        -FfmpegDir $FfmpegDir `
        -FixturesDir $FixturesDir
    if ($LASTEXITCODE -ne 0) {
        throw "Parity Gate failed (exit $LASTEXITCODE). Aborting benchmarks."
    }
}

foreach ($req in @($PythonCli, $RustCli, $PythonUdExe)) {
    if (-not (Test-Path -LiteralPath $req)) {
        throw "Required binary not found: $req"
    }
}

$smallMp4  = Join-Path $FixturesDir "small_720p_3s.mp4"
$mediumMp4 = Join-Path $FixturesDir "medium_1080p_15s.mp4"
$largeMp4  = Join-Path $FixturesDir "large_1080p_45s.mp4"
$payload10 = Join-Path $FixturesDir "payload_10mb.bin"
foreach ($f in @($smallMp4, $mediumMp4, $largeMp4, $payload10)) {
    if (-not (Test-Path -LiteralPath $f)) {
        throw "Missing fixture: $f. Run generate-fixtures.ps1 first."
    }
}

$httpBenchPy = Join-Path $PSScriptRoot "bench_http_sse.py"
$loopbackPy = Join-Path $PSScriptRoot "https_loopback.py"

$origPath = $env:PATH
$origAppData = $env:APPDATA
$origLocalAppData = $env:LOCALAPPDATA
$origCurlCa = $env:CURL_CA_BUNDLE
$origSslCert = $env:SSL_CERT_FILE

$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("x1t_bench_" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $tmpRoot -Force | Out-Null

function Get-FreeTcpPort {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    return $port
}

function Get-StatsFromSamples {
    param([double[]]$Samples)
    $json = ConvertTo-Json -InputObject @($Samples) -Compress
    $res = Invoke-TimedProcess $script:pythonBin @($httpBenchPy, "stats", "--samples-json", $json)
    return ($res.Stdout | ConvertFrom-Json)
}

function Format-ProcessArgs {
    param([string[]]$ArgList)
    $quoted = foreach ($a in $ArgList) {
        if ($null -eq $a -or $a -eq "") {
            '""'
        } elseif ($a -match '[\s"]') {
            '"' + (($a -replace '(\\*)"', '$1$1\"') -replace '(\\+)$', '$1$1') + '"'
        } else {
            $a
        }
    }
    return ($quoted -join ' ')
}

function Invoke-TimedProcess {
    param(
        [string]$Exe,
        [string[]]$CliArgs,
        [int[]]$AllowedExitCodes = @(0)
    )
    $pinfo = New-Object System.Diagnostics.ProcessStartInfo
    $pinfo.FileName = $Exe
    $pinfo.Arguments = Format-ProcessArgs $CliArgs
    $pinfo.RedirectStandardOutput = $true
    $pinfo.RedirectStandardError = $true
    $pinfo.UseShellExecute = $false
    $pinfo.CreateNoWindow = $true

    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $pinfo
    [void]$proc.Start()
    $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
    $stderrTask = $proc.StandardError.ReadToEndAsync()
    $peakWs = 0L
    $cpuSec = 0.0
    while (-not $proc.HasExited) {
        try {
            $proc.Refresh()
            if ($proc.PeakWorkingSet64 -gt $peakWs) { $peakWs = $proc.PeakWorkingSet64 }
            $cpuSec = $proc.TotalProcessorTime.TotalSeconds
        } catch {}
        Start-Sleep -Milliseconds 10
    }
    $proc.WaitForExit()
    $sw.Stop()
    try {
        if ($proc.PeakWorkingSet64 -gt $peakWs) { $peakWs = $proc.PeakWorkingSet64 }
        $cpuSec = $proc.TotalProcessorTime.TotalSeconds
    } catch {}
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    if ($proc.ExitCode -notin $AllowedExitCodes) {
        throw "Command '$Exe $($CliArgs -join ' ')' exited with $($proc.ExitCode): $stderr"
    }
    return @{
        ElapsedMs  = $sw.Elapsed.TotalMilliseconds
        PeakWsBytes = $peakWs
        CpuSeconds = $cpuSec
        Stdout     = $stdout
        ExitCode   = $proc.ExitCode
    }
}

function Measure-Scenario {
    param(
        [string]$Label,
        [scriptblock]$Action
    )
    Write-Host "[bench] $Label ($Warmup warmup + $Iterations timed)..."
    for ($w = 0; $w -lt $Warmup; $w++) {
        $null = & $Action
    }
    $samples = New-Object System.Collections.Generic.List[double]
    $peakWsMax = 0L
    $cpuSamples = New-Object System.Collections.Generic.List[double]
    for ($i = 0; $i -lt $Iterations; $i++) {
        $r = & $Action
        if ($r -is [hashtable] -and $r.ContainsKey("ElapsedMs")) {
            [void]$samples.Add([double]$r.ElapsedMs)
            if ($r.ContainsKey("PeakWsBytes") -and [long]$r.PeakWsBytes -gt $peakWsMax) {
                $peakWsMax = [long]$r.PeakWsBytes
            }
            if ($r.ContainsKey("CpuSeconds")) {
                [void]$cpuSamples.Add([double]$r.CpuSeconds)
            }
        } else {
            [void]$samples.Add([double]$r)
        }
    }
    $stats = Get-StatsFromSamples -Samples ($samples.ToArray())
    if ($peakWsMax -gt 0) {
        $stats | Add-Member -NotePropertyName "peak_working_set_mb" -NotePropertyValue ([math]::Round($peakWsMax / 1MB, 3))
    }
    if ($cpuSamples.Count -gt 0) {
        $avgCpu = ($cpuSamples | Measure-Object -Average).Average
        $stats | Add-Member -NotePropertyName "mean_cpu_seconds" -NotePropertyValue ([math]::Round($avgCpu, 4))
    }
    return $stats
}

function Get-DirSizeBytes {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path)) { return 0L }
    if ((Get-Item -LiteralPath $Path) -is [System.IO.FileInfo]) {
        return (Get-Item -LiteralPath $Path).Length
    }
    $sum = (Get-ChildItem -LiteralPath $Path -Recurse -File | Measure-Object -Property Length -Sum).Sum
    if ($null -eq $sum) { return 0L }
    return [long]$sum
}

try {
    $env:PATH = "$FfmpegDir;$origPath"
    $script:pythonBin = (Invoke-TimedProcess "python" @("-c", "import sys; print(sys.executable)")).Stdout.Trim()
    if (-not $script:pythonBin -or -not (Test-Path -LiteralPath $script:pythonBin)) {
        $script:pythonBin = "python"
    }
    $isolatedAppData = Join-Path $tmpRoot "appdata"
    $fpsDataDir = Join-Path $isolatedAppData "FPSPatcherStudio"
    New-Item -ItemType Directory -Path $fpsDataDir -Force | Out-Null
    $env:APPDATA = $isolatedAppData

    $sampleHistory = @(
        @{
            job_id           = "11111111222233334444555566667777"
            timestamp        = "2026-11-25T12:00:00+07:00"
            src              = $smallMp4
            output           = (Join-Path $tmpRoot "sample_out.mp4")
            backup           = $null
            timescale        = 60000
            strategy         = "zilem-mobile"
            platform_profile = "tiktok"
            rolled_back      = $false
        }
    )
    $histText = ConvertTo-Json -InputObject @($sampleHistory) -Depth 5
    [System.IO.File]::WriteAllText((Join-Path $fpsDataDir "job_history.json"), $histText, [System.Text.UTF8Encoding]::new($false))

    # Probe baseline fallback when frozen x1t-cli.exe lacks probe-and-score
    $probePyExe = $PythonCli
    $probePyPrefix = @()
    $probeTest = Invoke-TimedProcess -Exe $PythonCli -CliArgs @("fps", "probe-and-score", $smallMp4, "--profile", "tiktok", "--json") -AllowedExitCodes @(0, 2)
    if ($probeTest.ExitCode -ne 0 -and $PythonVenv -and (Test-Path -LiteralPath $PythonVenv) -and (Test-Path -LiteralPath $PythonCliScript)) {
        $probePyExe = $PythonVenv
        $probePyPrefix = @($PythonCliScript)
    }

    # 1. Cold-start CLI
    $coldStart = [ordered]@{
        fps_settings_get = [ordered]@{
            python = Measure-Scenario "cold-start fps-settings get (Python)" { Invoke-TimedProcess $PythonCli @("fps-settings", "get") }
            rust   = Measure-Scenario "cold-start fps-settings get (Rust)"   { Invoke-TimedProcess $RustCli   @("fps-settings", "get") }
        }
        fps_history = [ordered]@{
            python = Measure-Scenario "cold-start fps history (Python)" { Invoke-TimedProcess $PythonCli @("fps", "history", "--limit", "20", "--json") }
            rust   = Measure-Scenario "cold-start fps history (Rust)"   { Invoke-TimedProcess $RustCli   @("fps", "history", "--limit", "20", "--json") }
        }
        usage_error = [ordered]@{
            python = Measure-Scenario "cold-start usage error (Python)" { Invoke-TimedProcess $PythonCli @() @(2) }
            rust   = Measure-Scenario "cold-start usage error (Rust)"   { Invoke-TimedProcess $RustCli   @() @(2) }
        }
    }

    # 2. CPU-bound core processing
    $fixturesMap = [ordered]@{
        small  = $smallMp4
        medium = $mediumMp4
        large  = $largeMp4
    }
    $cpuBound = [ordered]@{}
    foreach ($fxName in $fixturesMap.Keys) {
        $fxPath = $fixturesMap[$fxName]
        $fxResults = [ordered]@{}
        foreach ($strat in @("zilem-mobile", "bxd-clean", "direct-atom")) {
            $pyOut = Join-Path $tmpRoot "bench_py\${fxName}_${strat}"
            $rsOut = Join-Path $tmpRoot "bench_rs\${fxName}_${strat}"
            New-Item -ItemType Directory -Path $pyOut, $rsOut -Force | Out-Null
            $fxResults[$strat] = [ordered]@{
                python = Measure-Scenario "patch $fxName [$strat] (Python)" {
                    Invoke-TimedProcess $PythonCli @("fps", "patch", $fxPath, "--strategy", $strat, "--preset", "60", "--profile", "tiktok", "--output", $pyOut, "--overwrite", "--json")
                }
                rust = Measure-Scenario "patch $fxName [$strat] (Rust)" {
                    Invoke-TimedProcess $RustCli @("fps", "patch", $fxPath, "--strategy", $strat, "--preset", "60", "--profile", "tiktok", "--output", $rsOut, "--overwrite", "--json")
                }
            }
        }
        $fxResults["probe_and_score"] = [ordered]@{
            python = Measure-Scenario "probe-and-score $fxName (Python)" {
                Invoke-TimedProcess $probePyExe ($probePyPrefix + @("fps", "probe-and-score", $fxPath, "--profile", "tiktok", "--json"))
            }
            rust = Measure-Scenario "probe-and-score $fxName (Rust)" {
                Invoke-TimedProcess $RustCli @("fps", "probe-and-score", $fxPath, "--profile", "tiktok", "--json")
            }
        }
        $cpuBound[$fxName] = $fxResults
    }

    # 3. Async I/O & SSE streaming
    function Measure-UdServer {
        param([string]$Name, [string]$Exe, [string[]]$ExtraArgs = @())
        $port = Get-FreeTcpPort
        $token = "bench-token-123"
        $udTmp = Join-Path $tmpRoot "ud_$Name"
        New-Item -ItemType Directory -Path $udTmp -Force | Out-Null

        $pinfo = New-Object System.Diagnostics.ProcessStartInfo
        $pinfo.FileName = $Exe
        $pinfo.Arguments = Format-ProcessArgs (@("--port", "$port") + $ExtraArgs)
        $pinfo.Environment["APP_SESSION_TOKEN"] = $token
        $pinfo.Environment["BACKEND_PORT"] = "$port"
        $pinfo.Environment["PORT"] = "$port"
        $pinfo.Environment["TMP_DIR"] = $udTmp
        $pinfo.Environment["UD_HISTORY_FILE"] = (Join-Path $udTmp "ud_history.json")
        $pinfo.Environment["FRONTEND_ORIGIN"] = "http://tauri.localhost"
        $pinfo.UseShellExecute = $false
        $pinfo.CreateNoWindow = $true
        $pinfo.RedirectStandardOutput = $true
        $pinfo.RedirectStandardError = $true

        $swStart = [System.Diagnostics.Stopwatch]::StartNew()
        $proc = New-Object System.Diagnostics.Process
        $proc.StartInfo = $pinfo
        [void]$proc.Start()
        $proc.BeginOutputReadLine()
        $proc.BeginErrorReadLine()
        try {
            $null = Invoke-TimedProcess $script:pythonBin @($httpBenchPy, "wait-health", "--url", "http://127.0.0.1:$port/health", "--timeout", "25")
            $swStart.Stop()

            Start-Sleep -Seconds 2
            $proc.Refresh()
            $idleWsMb = [math]::Round($proc.WorkingSet64 / 1MB, 3)
            $idlePeakMb = [math]::Round($proc.PeakWorkingSet64 / 1MB, 3)
            $idleCpuS = [math]::Round($proc.TotalProcessorTime.TotalSeconds, 4)

            Write-Host "[bench] $Name HTTP + SSE ($Warmup warmup + $Iterations timed)..."
            $benchRes = Invoke-TimedProcess $script:pythonBin @($httpBenchPy, "bench-server", "--port", "$port", "--token", $token, "--warmup", "$Warmup", "--iterations", "$Iterations", "--fanout-clients", "16")
            $benchObj = $benchRes.Stdout | ConvertFrom-Json

            $proc.Refresh()
            $loadPeakMb = [math]::Round($proc.PeakWorkingSet64 / 1MB, 3)
            $loadCpuS = [math]::Round($proc.TotalProcessorTime.TotalSeconds, 4)

            return [ordered]@{
                startup_to_health_ms = [math]::Round($swStart.Elapsed.TotalMilliseconds, 3)
                endpoints            = $benchObj
                idle_profile         = [ordered]@{
                    working_set_mb      = $idleWsMb
                    peak_working_set_mb = $idlePeakMb
                    cpu_seconds         = $idleCpuS
                }
                loaded_profile       = [ordered]@{
                    peak_working_set_mb = $loadPeakMb
                    cpu_seconds         = $loadCpuS
                }
            }
        } finally {
            if (-not $proc.HasExited) {
                Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
            }
        }
    }

    $udBench = [ordered]@{
        python = Measure-UdServer "python_ud_engine" $PythonUdExe
    }
    if (Test-Path -LiteralPath $RustUdExe) {
        $udBench["rust"] = Measure-UdServer "rust_x1t_ud" $RustUdExe
    } else {
        $udBench["rust"] = [ordered]@{ status = "binary_not_found"; expected_path = $RustUdExe }
    }

    # Loopback 10 MB CDN download benchmark
    $readyFile = Join-Path $tmpRoot "bench_loopback.json"
    $srvProc = Start-Process -FilePath $script:pythonBin -ArgumentList @($loopbackPy, "--root", $FixturesDir, "--ready-file", $readyFile) -PassThru -WindowStyle Hidden
    try {
        $deadline = (Get-Date).AddSeconds(10)
        while (-not (Test-Path -LiteralPath $readyFile) -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 100
        }
        $srv = Get-Content -LiteralPath $readyFile -Raw | ConvertFrom-Json
        $env:CURL_CA_BUNDLE = $srv.cert
        $env:SSL_CERT_FILE = $srv.cert
        $dlUrl = "$($srv.url_base)/payload_10mb.bin"
        $pyDlOut = Join-Path $tmpRoot "dl_py.bin"
        $rsDlOut = Join-Path $tmpRoot "dl_rs.bin"
        $cdnDownload = [ordered]@{
            python = Measure-Scenario "10MB loopback download (Python)" { Invoke-TimedProcess $PythonCli @("download", $dlUrl, $pyDlOut) }
            rust   = Measure-Scenario "10MB loopback download (Rust)"   { Invoke-TimedProcess $RustCli   @("download", $dlUrl, $rsDlOut) }
        }
    } finally {
        if ($srvProc -and -not $srvProc.HasExited) {
            Stop-Process -Id $srvProc.Id -Force -ErrorAction SilentlyContinue
        }
    }

    # 4. Tauri IPC round-trip comparison (subprocess bridge vs Rust in-process)
    $criterionInProcess = [ordered]@{}
    $cargoCmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargoCmd) {
        Write-Host "[bench] Running Criterion in-process mp4_bench..."
        $manifestPath = Join-Path $repoRoot "Cargo.toml"
        $benchRun = Invoke-TimedProcess $cargoCmd.Source @("bench", "-p", "x1t-fps", "--bench", "mp4_bench", "--manifest-path", $manifestPath, "--", "--warm-up-time", "1", "--measurement-time", "2") @(0, 1)
        if ($benchRun.ExitCode -eq 0) {
            $critDir = Join-Path $repoRoot "target\criterion"
            if (Test-Path -LiteralPath $critDir) {
                Get-ChildItem -LiteralPath $critDir -Recurse -Filter "estimates.json" | Where-Object { $_.Directory.Name -eq "new" } | ForEach-Object {
                    $rel = $_.FullName.Substring($critDir.Length + 1).Replace("\new\estimates.json", "").Replace("\", "/")
                    $est = Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json
                    $criterionInProcess[$rel] = [ordered]@{
                        mean_ms   = [math]::Round($est.mean.point_estimate / 1e6, 6)
                        median_ms = [math]::Round($est.median.point_estimate / 1e6, 6)
                        stddev_ms = [math]::Round($est.std_dev.point_estimate / 1e6, 6)
                    }
                }
            }
        }
    }

    $rustInProcessIpc = $null
    $ipcBenchExe = Join-Path $repoRoot "src-tauri\target\release\ipc_bench.exe"
    if (Test-Path -LiteralPath $ipcBenchExe) {
        Write-Host "[bench] Running Tauri in-process ipc_bench ($Warmup warmup + $Iterations timed)..."
        $ipcRes = Invoke-TimedProcess $ipcBenchExe @("--warmup", "$Warmup", "--iterations", "$Iterations", "--probe", $smallMp4)
        $rustInProcessIpc = $ipcRes.Stdout | ConvertFrom-Json
    }

    $tauriIpc = [ordered]@{
        subprocess_bridge_fps_settings_get = Measure-Scenario "Tauri subprocess bridge: fps-settings get" {
            $r = Invoke-TimedProcess $PythonCli @("fps-settings", "get")
            $null = $r.Stdout | ConvertFrom-Json
            return $r
        }
        subprocess_bridge_probe_small = Measure-Scenario "Tauri subprocess bridge: probe-and-score small" {
            $r = Invoke-TimedProcess $probePyExe ($probePyPrefix + @("fps", "probe-and-score", $smallMp4, "--profile", "tiktok", "--json"))
            $null = $r.Stdout | ConvertFrom-Json
            return $r
        }
        rust_in_process_tauri_ipc         = $rustInProcessIpc
        rust_cli_release_fps_settings_get = $coldStart.fps_settings_get.rust
        rust_cli_release_probe_small      = $cpuBound.small.probe_and_score.rust
        rust_in_process_criterion_ms      = $criterionInProcess
    }

    # 5. Memory, CPU & Disk Footprint
    $pySidecarCliBytes = Get-DirSizeBytes (Join-Path $repoRoot "sidecars\x1t-cli")
    $pySidecarUdBytes  = Get-DirSizeBytes (Join-Path $repoRoot "sidecars\ud-engine")
    $rsCliBytes        = Get-DirSizeBytes $RustCli
    $rsUdBytes         = Get-DirSizeBytes $RustUdExe

    $diskFootprint = [ordered]@{
        python_sidecar_x1t_cli_bytes = $pySidecarCliBytes
        python_sidecar_ud_bytes      = $pySidecarUdBytes
        python_total_bytes           = $pySidecarCliBytes + $pySidecarUdBytes
        python_total_mb              = [math]::Round(($pySidecarCliBytes + $pySidecarUdBytes) / 1MB, 2)
        rust_x1t_cli_release_bytes   = $rsCliBytes
        rust_x1t_ud_release_bytes    = $rsUdBytes
        rust_total_bytes             = $rsCliBytes + $rsUdBytes
        rust_total_mb                = [math]::Round(($rsCliBytes + $rsUdBytes) / 1MB, 2)
    }

    $results = [ordered]@{
        metadata = [ordered]@{
            timestamp_utc = (Get-Date).ToUniversalTime().ToString("o")
            os            = [System.Environment]::OSVersion.VersionString
            arch          = $env:PROCESSOR_ARCHITECTURE
            warmup_runs   = $Warmup
            iterations    = $Iterations
            python_cli    = $PythonCli
            rust_cli      = $RustCli
            python_ud     = $PythonUdExe
            rust_ud       = $RustUdExe
        }
        cold_start_cli = $coldStart
        cpu_bound      = $cpuBound
        async_io_sse   = [ordered]@{
            ud_server    = $udBench
            cdn_10mb     = $cdnDownload
        }
        tauri_ipc      = $tauriIpc
        heavy_workload_profile = [ordered]@{
            zilem_mobile_large_python = $cpuBound.large."zilem-mobile".python
            zilem_mobile_large_rust   = $cpuBound.large."zilem-mobile".rust
        }
        disk_footprint = $diskFootprint
    }

    $resultsJson = $results | ConvertTo-Json -Depth 12
    [System.IO.File]::WriteAllText($ResultsPath, $resultsJson, [System.Text.UTF8Encoding]::new($false))
    Write-Host ""
    Write-Host "Benchmark results written to $ResultsPath"
} finally {
    $env:PATH = $origPath
    $env:APPDATA = $origAppData
    $env:LOCALAPPDATA = $origLocalAppData
    $env:CURL_CA_BUNDLE = $origCurlCa
    $env:SSL_CERT_FILE = $origSslCert
    if (Test-Path -LiteralPath $tmpRoot) {
        Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
