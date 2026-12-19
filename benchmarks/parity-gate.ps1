<#
.SYNOPSIS
    Parity Gate comparing Python x1t-cli vs Rust --release x1t-cli across CLI, probe-and-score, all 14 patch strategies, and loopback download.
#>
[CmdletBinding()]
param(
    [string]$PythonCli = "",
    [string]$PythonVenv = "",
    [string]$PythonCliScript = "",
    [string]$RustCli = "",
    [string]$FfmpegDir = "",
    [string]$FixturesDir = "",
    [switch]$RustOnly
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path $PSScriptRoot -Parent
$parentRoot = Split-Path $repoRoot -Parent
if (-not $PythonVenv) {
    $PythonVenv = if ($env:PYTHON_VENV) { $env:PYTHON_VENV } else { Join-Path $parentRoot "fps-patcher-studio\.venv\Scripts\python.exe" }
}
if (-not $PythonCli) {
    $PythonCli = Join-Path $repoRoot "sidecars\x1t-cli\x1t-cli.exe"
}
if (-not $PythonCliScript) {
    $PythonCliScript = Join-Path $repoRoot "engine\x1t_cli.py"
}
if (-not $RustCli) {
    $RustCli = Join-Path $repoRoot "target\release\x1t-cli.exe"
}
if (-not $FfmpegDir) {
    $localFfmpegDir = Join-Path $repoRoot "sidecars\bin"
    if (Test-Path -LiteralPath (Join-Path $localFfmpegDir "ffprobe.exe")) {
        $FfmpegDir = $localFfmpegDir
    } else {
        $fpCmd = Get-Command ffprobe -ErrorAction SilentlyContinue
        if ($fpCmd) {
            $FfmpegDir = Split-Path $fpCmd.Source -Parent
        }
    }
}
if (-not $FixturesDir) {
    $FixturesDir = Join-Path $PSScriptRoot "fixtures"
}

$ffprobeExe = if ($FfmpegDir) { Join-Path $FfmpegDir "ffprobe.exe" } else { "" }
foreach ($req in @($RustCli, $ffprobeExe, (Join-Path $FixturesDir "small_720p_3s.mp4"), (Join-Path $FixturesDir "payload_10mb.bin"))) {
    if (-not $req -or -not (Test-Path -LiteralPath $req)) {
        throw "Parity Gate prerequisite missing: $req"
    }
}

$validatePy = Join-Path $PSScriptRoot "validate_mp4.py"
$loopbackPy = Join-Path $PSScriptRoot "https_loopback.py"
$smallFixture = Join-Path $FixturesDir "small_720p_3s.mp4"
$payload10mb = Join-Path $FixturesDir "payload_10mb.bin"

$origPath = $env:PATH
$origAppData = $env:APPDATA
$origLocalAppData = $env:LOCALAPPDATA
$origCurlCa = $env:CURL_CA_BUNDLE
$origSslCert = $env:SSL_CERT_FILE

$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("x1t_parity_" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $tmpRoot -Force | Out-Null

$pyPrefixArgs = @()
$PythonRunner = ""
$usePythonRef = $false
if (-not $RustOnly) {
    if (Test-Path -LiteralPath $PythonCli) {
        $PythonRunner = $PythonCli
        $usePythonRef = $true
    } elseif ($PythonVenv -and (Test-Path -LiteralPath $PythonVenv)) {
        & $PythonVenv -c "import fps_patcher" 2>$null
        if ($LASTEXITCODE -eq 0) {
            if (-not (Test-Path -LiteralPath $PythonCliScript)) {
                $extractedRef = Join-Path $tmpRoot "x1t_cli_ref.py"
                $refLines = git -C $repoRoot show "v1.0.6-pre-rust:engine/x1t_cli.py" 2>$null
                if ($LASTEXITCODE -eq 0 -and $refLines) {
                    [System.IO.File]::WriteAllLines($extractedRef, $refLines, [System.Text.UTF8Encoding]::new($false))
                    $PythonCliScript = $extractedRef
                }
            }
            if (Test-Path -LiteralPath $PythonCliScript) {
                $PythonRunner = $PythonVenv
                $pyPrefixArgs = @($PythonCliScript)
                $usePythonRef = $true
            }
        }
    }
}

$failures = New-Object System.Collections.Generic.List[string]
$passed = 0

function Assert-True {
    param([bool]$Cond, [string]$Label, [string]$Detail = "")
    if ($Cond) {
        $script:passed++
        Write-Host "[PASS] $Label"
    } else {
        $msg = if ($Detail) { "$Label :: $Detail" } else { $Label }
        $script:failures.Add($msg)
        Write-Host "[FAIL] $msg" -ForegroundColor Red
    }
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

function Invoke-Cli {
    param([string]$Exe, [string[]]$CliArgs, [string[]]$PrefixArgs = @())
    $allArgs = @($PrefixArgs) + @($CliArgs)
    $pinfo = New-Object System.Diagnostics.ProcessStartInfo
    $pinfo.FileName = $Exe
    $pinfo.Arguments = Format-ProcessArgs $allArgs
    $pinfo.RedirectStandardOutput = $true
    $pinfo.RedirectStandardError = $true
    $pinfo.UseShellExecute = $false
    $pinfo.CreateNoWindow = $true
    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $pinfo
    [void]$proc.Start()
    $outTask = $proc.StandardOutput.ReadToEndAsync()
    $errTask = $proc.StandardError.ReadToEndAsync()
    $proc.WaitForExit()
    $stdout = $outTask.GetAwaiter().GetResult()
    $stderr = $errTask.GetAwaiter().GetResult()
    return @{
        ExitCode = $proc.ExitCode
        Stdout   = $stdout.Trim()
        Stderr   = $stderr.Trim()
    }
}

function Compare-JsonObjects {
    param($A, $B, [string]$PathPrefix = "")
    if ($null -eq $A -and $null -eq $B) { return @() }
    if ($null -eq $A -or $null -eq $B) { return @("${PathPrefix}: null mismatch ($A vs $B)") }

    if ($A -is [System.Management.Automation.PSCustomObject] -or $A -is [hashtable]) {
        $diffs = @()
        $keysA = @($A.PSObject.Properties.Name | Sort-Object)
        $keysB = @($B.PSObject.Properties.Name | Sort-Object)
        $onlyA = $keysA | Where-Object { $_ -notin $keysB }
        $onlyB = $keysB | Where-Object { $_ -notin $keysA }
        if ($onlyA) { $diffs += "${PathPrefix}: keys only in Python: $($onlyA -join ',')" }
        if ($onlyB) { $diffs += "${PathPrefix}: keys only in Rust: $($onlyB -join ',')" }
        foreach ($k in ($keysA | Where-Object { $_ -in $keysB })) {
            $diffs += Compare-JsonObjects $A.$k $B.$k "$PathPrefix.$k"
        }
        return $diffs
    }
    if ($A -is [System.Array]) {
        if (-not ($B -is [System.Array]) -or $A.Count -ne $B.Count) {
            return @("${PathPrefix}: array length mismatch ($($A.Count) vs $($B.Count))")
        }
        $diffs = @()
        for ($i = 0; $i -lt $A.Count; $i++) {
            $diffs += Compare-JsonObjects $A[$i] $B[$i] "${PathPrefix}[$i]"
        }
        return $diffs
    }
    if ($A -ne $B) {
        return @("${PathPrefix}: python='$A' rust='$B'")
    }
    return @()
}

try {
    $env:PATH = "$FfmpegDir;$origPath"
    $pyProbeExe = (Invoke-Cli "python" @("-c", "import sys; print(sys.executable)")).Stdout.Trim()
    if (-not $pyProbeExe -or -not (Test-Path -LiteralPath $pyProbeExe)) {
        $pyProbeExe = "python"
    }
    $isolatedAppData = Join-Path $tmpRoot "appdata"
    $fpsDataDir = Join-Path $isolatedAppData "FPSPatcherStudio"
    New-Item -ItemType Directory -Path $fpsDataDir -Force | Out-Null
    $env:APPDATA = $isolatedAppData

    # Seed identical deterministic job_history.json for history parity
    $sampleHistory = @(
        @{
            job_id           = "11111111222233334444555566667777"
            timestamp        = "2026-11-25T12:00:00+07:00"
            src              = $smallFixture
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

    if ($usePythonRef) {
        Write-Host "=== Parity Gate: Python ($PythonRunner) vs Rust ($RustCli) ==="
    } else {
        Write-Host "=== Parity Gate (Rust Self-Check / CI Mode): Rust ($RustCli) ==="
    }

    # 1. fps-settings get
    $rsSettings = Invoke-Cli $RustCli @("fps-settings", "get")
    $settingsOk = ($rsSettings.ExitCode -eq 0)
    $settingsDiff = @()
    if ($usePythonRef) {
        $pySettings = Invoke-Cli $PythonRunner @("fps-settings", "get") $pyPrefixArgs
        $settingsOk = $settingsOk -and ($pySettings.ExitCode -eq 0)
        if ($settingsOk) {
            $pyJson = $pySettings.Stdout | ConvertFrom-Json
            $rsJson = $rsSettings.Stdout | ConvertFrom-Json
            $settingsDiff = Compare-JsonObjects $pyJson $rsJson "settings"
        }
    } elseif ($settingsOk) {
        $rsJson = $rsSettings.Stdout | ConvertFrom-Json
        if (-not $rsJson.strategy) {
            $settingsDiff = @("missing strategy key in fps-settings output")
        }
    }
    Assert-True ($settingsOk -and $settingsDiff.Count -eq 0) "fps-settings get" ($settingsDiff -join "; ")

    # 2. fps history --limit 20 --json
    $rsHist = Invoke-Cli $RustCli @("fps", "history", "--limit", "20", "--json")
    $histOk = ($rsHist.ExitCode -eq 0)
    $histDiff = @()
    if ($usePythonRef) {
        $pyHist = Invoke-Cli $PythonRunner @("fps", "history", "--limit", "20", "--json") $pyPrefixArgs
        $histOk = $histOk -and ($pyHist.ExitCode -eq 0)
        if ($histOk) {
            $pyH = @(ConvertFrom-Json $pyHist.Stdout)
            $rsH = @(ConvertFrom-Json $rsHist.Stdout)
            if ($pyH.Count -eq 0 -or $rsH.Count -eq 0) {
                $histDiff = @("expected non-empty history array (py=$($pyH.Count) rs=$($rsH.Count))")
            } else {
                $histDiff = Compare-JsonObjects $pyH $rsH "history"
            }
        }
    } elseif ($histOk) {
        $rsH = @(ConvertFrom-Json $rsHist.Stdout)
        if ($rsH.Count -eq 0 -or $rsH[0].job_id -ne "11111111222233334444555566667777") {
            $histDiff = @("seeded history entry mismatch (count=$($rsH.Count))")
        }
    }
    Assert-True ($histOk -and $histDiff.Count -eq 0) "fps history --limit 20 --json" ($histDiff -join "; ")

    # 3. Usage error (exit 2)
    $rsUsage = Invoke-Cli $RustCli @()
    if ($usePythonRef) {
        $pyUsage = Invoke-Cli $PythonRunner @() $pyPrefixArgs
        Assert-True ($pyUsage.ExitCode -eq 2 -and $rsUsage.ExitCode -eq 2) "usage error exit code 2" "python=$($pyUsage.ExitCode) rust=$($rsUsage.ExitCode)"
    } else {
        Assert-True ($rsUsage.ExitCode -eq 2) "usage error exit code 2" "rust=$($rsUsage.ExitCode)"
    }

    # 4. Invalid checker URL (non-zero)
    $rsBadUrl = Invoke-Cli $RustCli @("checker", "not-a-valid-url", "--json")
    if ($usePythonRef) {
        $pyBadUrl = Invoke-Cli $PythonRunner @("checker", "not-a-valid-url", "--json") $pyPrefixArgs
        Assert-True ($pyBadUrl.ExitCode -ne 0 -and $rsBadUrl.ExitCode -ne 0) "invalid checker URL non-zero" "python=$($pyBadUrl.ExitCode) rust=$($rsBadUrl.ExitCode)"
    } else {
        Assert-True ($rsBadUrl.ExitCode -ne 0) "invalid checker URL non-zero" "rust=$($rsBadUrl.ExitCode)"
    }

    # 5. fps probe-and-score <fixture> --profile tiktok --json
    $rsPS = Invoke-Cli $RustCli @("fps", "probe-and-score", $smallFixture, "--profile", "tiktok", "--json")
    $psDetail = ""
    $psMatch = $false
    if ($usePythonRef) {
        $pyPS = Invoke-Cli $PythonRunner @("fps", "probe-and-score", $smallFixture, "--profile", "tiktok", "--json") $pyPrefixArgs
        if ($pyPS.ExitCode -eq 0 -and $rsPS.ExitCode -eq 0) {
            $pObj = $pyPS.Stdout | ConvertFrom-Json
            $rObj = $rsPS.Stdout | ConvertFrom-Json
            $diffs = @()
            if ($pObj.probe.file.codec -ne $rObj.probe.file.codec) { $diffs += "codec" }
            if ($pObj.probe.file.width -ne $rObj.probe.file.width) { $diffs += "width" }
            if ($pObj.probe.file.height -ne $rObj.probe.file.height) { $diffs += "height" }
            if ([math]::Abs([double]$pObj.probe.file.fps - [double]$rObj.probe.file.fps) -gt 0.001) { $diffs += "fps" }
            if ($pObj.score.score -ne $rObj.score.score) { $diffs += "score ($($pObj.score.score) vs $($rObj.score.score))" }
            if ($pObj.score.status -ne $rObj.score.status) { $diffs += "status ($($pObj.score.status) vs $($rObj.score.status))" }
            $pyIds = @($pObj.score.checks | ForEach-Object { "$($_.id):$($_.status)" }) -join ","
            $rsIds = @($rObj.score.checks | ForEach-Object { "$($_.id):$($_.status)" }) -join ","
            if ($pyIds -ne $rsIds) { $diffs += "checks ($pyIds vs $rsIds)" }
            $psMatch = ($diffs.Count -eq 0)
            $psDetail = $diffs -join "; "
        } else {
            $psDetail = "python_rc=$($pyPS.ExitCode) rust_rc=$($rsPS.ExitCode)"
        }
    } else {
        if ($rsPS.ExitCode -eq 0) {
            $rObj = $rsPS.Stdout | ConvertFrom-Json
            $diffs = @()
            if ($rObj.probe.file.codec -ne "h264") { $diffs += "codec=$($rObj.probe.file.codec)" }
            if ($rObj.probe.file.width -ne 1280) { $diffs += "width=$($rObj.probe.file.width)" }
            if ($rObj.probe.file.height -ne 720) { $diffs += "height=$($rObj.probe.file.height)" }
            if ([math]::Abs([double]$rObj.probe.file.fps - 60.0) -gt 0.1) { $diffs += "fps=$($rObj.probe.file.fps)" }
            if ($rObj.score.score -lt 0 -or $rObj.score.score -gt 100 -or @($rObj.score.checks).Count -eq 0) { $diffs += "invalid score" }
            $psMatch = ($diffs.Count -eq 0)
            $psDetail = $diffs -join "; "
        } else {
            $psDetail = "rust_rc=$($rsPS.ExitCode)"
        }
    }
    Assert-True $psMatch "fps probe-and-score --profile tiktok" $psDetail

    # 6. fps patch across all 14 strategies
    $strategies = @(
        "zilem-mobile", "zilem-v3", "zilem",
        "tiktok-ts-remux", "tiktok-ts-1080", "tiktok-ts",
        "bxd-mobile", "bxd-pc", "bxd-hybrid", "bxd-clean", "bxd-experimental",
        "v4-forensic", "direct-atom", "ffmpeg-copy"
    )
    foreach ($strat in $strategies) {
        $rsOutDir = Join-Path $tmpRoot "patch_rs\$strat"
        New-Item -ItemType Directory -Path $rsOutDir -Force | Out-Null
        $rsPatch = Invoke-Cli $RustCli @("fps", "patch", $smallFixture, "--strategy", $strat, "--preset", "60", "--profile", "tiktok", "--output", $rsOutDir, "--overwrite", "--json")

        if ($usePythonRef) {
            $pyOutDir = Join-Path $tmpRoot "patch_py\$strat"
            New-Item -ItemType Directory -Path $pyOutDir -Force | Out-Null
            $pyPatch = Invoke-Cli $PythonRunner @("fps", "patch", $smallFixture, "--strategy", $strat, "--preset", "60", "--profile", "tiktok", "--output", $pyOutDir, "--overwrite", "--json") $pyPrefixArgs
            if ($pyPatch.ExitCode -ne 0 -or $rsPatch.ExitCode -ne 0) {
                Assert-True $false "fps patch [$strat]" "python_rc=$($pyPatch.ExitCode) rust_rc=$($rsPatch.ExitCode) rs_err=$($rsPatch.Stderr)"
                continue
            }
            $pyFile = ($pyPatch.Stdout | ConvertFrom-Json).files[0].output
            $rsFile = ($rsPatch.Stdout | ConvertFrom-Json).files[0].output
            if (-not $pyFile -or -not $rsFile -or -not (Test-Path -LiteralPath $pyFile) -or -not (Test-Path -LiteralPath $rsFile)) {
                Assert-True $false "fps patch [$strat]" "missing output file(s)"
                continue
            }
            $valRes = Invoke-Cli $pyProbeExe @($validatePy, "--ffprobe", $ffprobeExe, "--strategy", $strat, "--python-out", $pyFile, "--rust-out", $rsFile)
        } else {
            if ($rsPatch.ExitCode -ne 0) {
                Assert-True $false "fps patch [$strat]" "rust_rc=$($rsPatch.ExitCode) rs_err=$($rsPatch.Stderr)"
                continue
            }
            $rsFile = ($rsPatch.Stdout | ConvertFrom-Json).files[0].output
            if (-not $rsFile -or -not (Test-Path -LiteralPath $rsFile)) {
                Assert-True $false "fps patch [$strat]" "missing output file"
                continue
            }
            $valRes = Invoke-Cli $pyProbeExe @($validatePy, "--ffprobe", $ffprobeExe, "--strategy", $strat, "--python-out", $rsFile, "--rust-out", $rsFile)
        }

        $valMsg = if ($valRes.Stderr) { "$($valRes.Stdout)`n$($valRes.Stderr)" } else { $valRes.Stdout }
        Assert-True ($valRes.ExitCode -eq 0) "fps patch [$strat] ffprobe + stco/co64 parity" $valMsg
    }

    # 7. download against temporary local loopback HTTPS server (SHA-256 parity)
    $readyFile = Join-Path $tmpRoot "loopback_ready.json"
    $serverProc = Start-Process -FilePath $pyProbeExe -ArgumentList @($loopbackPy, "--root", $FixturesDir, "--ready-file", $readyFile) -PassThru -WindowStyle Hidden
    try {
        $deadline = (Get-Date).AddSeconds(10)
        while (-not (Test-Path -LiteralPath $readyFile) -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 100
        }
        if (-not (Test-Path -LiteralPath $readyFile)) {
            throw "Loopback HTTPS server failed to become ready"
        }
        $srv = Get-Content -LiteralPath $readyFile -Raw | ConvertFrom-Json
        $env:CURL_CA_BUNDLE = $srv.cert
        $env:SSL_CERT_FILE = $srv.cert
        $dlUrl = "$($srv.url_base)/payload_10mb.bin"
        $pyDlOut = Join-Path $tmpRoot "py_payload_10mb.bin"
        $rsDlOut = Join-Path $tmpRoot "rs_payload_10mb.bin"

        $rsDl = Invoke-Cli $RustCli @("download", $dlUrl, $rsDlOut)
        $expectedHash = (Get-FileHash -LiteralPath $payload10mb -Algorithm SHA256).Hash

        if ($usePythonRef) {
            $checkerVenv = Join-Path $parentRoot "X1T Checker\.venv\Scripts\python.exe"
            $pyDownloadRunner = if ($pyPrefixArgs.Count -gt 0) {
                if (Test-Path -LiteralPath $checkerVenv) {
                    $checkerVenv
                } else {
                    $pyProbeExe
                }
            } else {
                $PythonRunner
            }
            $pyDl = Invoke-Cli $pyDownloadRunner @("download", $dlUrl, $pyDlOut) $pyPrefixArgs
            if ($pyDl.ExitCode -ne 0 -or $rsDl.ExitCode -ne 0 -or -not (Test-Path $pyDlOut) -or -not (Test-Path $rsDlOut)) {
                Assert-True $false "download loopback SHA-256 parity" "python_rc=$($pyDl.ExitCode) ($($pyDl.Stderr)) rust_rc=$($rsDl.ExitCode) ($($rsDl.Stderr))"
            } else {
                $pyHash = (Get-FileHash -LiteralPath $pyDlOut -Algorithm SHA256).Hash
                $rsHash = (Get-FileHash -LiteralPath $rsDlOut -Algorithm SHA256).Hash
                Assert-True ($pyHash -eq $expectedHash -and $rsHash -eq $expectedHash) "download loopback SHA-256 parity" "expected=$expectedHash py=$pyHash rs=$rsHash"
            }
        } else {
            if ($rsDl.ExitCode -ne 0 -or -not (Test-Path $rsDlOut)) {
                Assert-True $false "download loopback SHA-256 parity" "rust_rc=$($rsDl.ExitCode) ($($rsDl.Stderr))"
            } else {
                $rsHash = (Get-FileHash -LiteralPath $rsDlOut -Algorithm SHA256).Hash
                Assert-True ($rsHash -eq $expectedHash) "download loopback SHA-256 parity" "expected=$expectedHash rs=$rsHash"
            }
        }
    } finally {
        if ($serverProc -and -not $serverProc.HasExited) {
            Stop-Process -Id $serverProc.Id -Force -ErrorAction SilentlyContinue
        }
    }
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

Write-Host ""
Write-Host "Parity Gate summary: $passed passed, $($failures.Count) failed."
if ($failures.Count -gt 0) {
    exit 1
}
exit 0
