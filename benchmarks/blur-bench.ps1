param(
    [string]$InputVideo = "",
    [int]$SliceSeconds = 5,
    [string[]]$Multipliers = @("5x", "10x"),
    [string]$Model = "rife-v4.6",
    [string]$SvfiDir = ""
)

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$Ffmpeg = Join-Path $RepoRoot "sidecars\bin\ffmpeg.exe"
$Ffprobe = Join-Path $RepoRoot "sidecars\bin\ffprobe.exe"
$BlurBenchExe = Join-Path $RepoRoot "target\release\examples\blur_bench.exe"
$VsPipe = "C:\Program Files (x86)\blur\lib\vapoursynth\VSPipe.exe"
$BlurLibDir = "C:\Program Files (x86)\blur\lib"
$X1tBlurPy = Join-Path $RepoRoot "sidecars\blur\x1t_blur.py"
if ([string]::IsNullOrWhiteSpace($SvfiDir)) {
    $SvfiDir = [string]$env:SVFI_DIR
}
$SvfiOls = if (-not [string]::IsNullOrWhiteSpace($SvfiDir)) { Join-Path $SvfiDir "one_line_shot_args.exe" } else { "" }

if ([string]::IsNullOrWhiteSpace($InputVideo) -or -not (Test-Path -LiteralPath $InputVideo)) {
    throw "Input video not found. Pass -InputVideo <path-to-video>."
}
if (-not (Test-Path -LiteralPath $BlurBenchExe)) {
    Write-Host "Building release blur_bench example..."
    Push-Location $RepoRoot
    try {
        cargo build --release -p x1t-blur --example blur_bench
        if ($LASTEXITCODE -ne 0) { throw "Failed to build blur_bench" }
    } finally {
        Pop-Location
    }
}

$WorkDir = Join-Path $env:TEMP "x1t-blur-bench"
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null

$SlicePath = Join-Path $WorkDir ("slice_${SliceSeconds}s.mp4")
& $Ffmpeg -y -hide_banner -loglevel error -i $InputVideo -t $SliceSeconds -c copy $SlicePath
if ($LASTEXITCODE -ne 0) { throw "Failed to slice input video" }

$probeJson = & $Ffprobe -v error -show_entries "stream=codec_type,width,height,r_frame_rate,nb_frames,color_range" -of json $SlicePath | ConvertFrom-Json
$vStream = $probeJson.streams | Where-Object { $_.codec_type -eq "video" } | Select-Object -First 1
$SrcFrames = [int]$vStream.nb_frames
$Width = [int]$vStream.width
$Height = [int]$vStream.height
$ColorRange = if ($vStream.color_range) { $vStream.color_range } else { "tv" }
$rateParts = ($vStream.r_frame_rate -split "/")
$FpsNum = [int]$rateParts[0]
$FpsDen = if ($rateParts.Count -gt 1 -and [int]$rateParts[1] -gt 0) { [int]$rateParts[1] } else { 1 }
$SrcFps = [double]$FpsNum / [double]$FpsDen

function Get-VramUsedMb {
    try {
        $v = (& nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits 2>$null | Select-Object -First 1)
        if ($v) { return [double]($v.Trim()) }
    } catch {}
    return $null
}

function Get-ProcessTreeRamMb {
    param([int]$RootPid)
    try {
        $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, WorkingSetSize -ErrorAction SilentlyContinue
        $childrenByParent = @{}
        $wsByPid = @{}
        foreach ($p in $all) {
            $wsByPid[[int]$p.ProcessId] = [double]$p.WorkingSetSize
            $ppid = [int]$p.ParentProcessId
            if (-not $childrenByParent.ContainsKey($ppid)) {
                $childrenByParent[$ppid] = New-Object System.Collections.Generic.List[int]
            }
            $childrenByParent[$ppid].Add([int]$p.ProcessId)
        }
        $queue = New-Object System.Collections.Generic.Queue[int]
        $queue.Enqueue($RootPid)
        $seen = New-Object System.Collections.Generic.HashSet[int]
        $totalBytes = 0.0
        while ($queue.Count -gt 0) {
            $cur = $queue.Dequeue()
            if (-not $seen.Add($cur)) { continue }
            if ($wsByPid.ContainsKey($cur)) { $totalBytes += $wsByPid[$cur] }
            if ($childrenByParent.ContainsKey($cur)) {
                foreach ($c in $childrenByParent[$cur]) { $queue.Enqueue($c) }
            }
        }
        return ($totalBytes / 1MB)
    } catch {
        return 0.0
    }
}

function Run-MeasuredCommand {
    param(
        [string]$FilePath,
        [string[]]$ArgumentList,
        [string]$WorkingDirectory = $RepoRoot
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = ($ArgumentList | ForEach-Object {
        if ($_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ }
    }) -join " "
    $psi.WorkingDirectory = $WorkingDirectory
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true

    $proc = [System.Diagnostics.Process]::Start($psi)
    $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
    $stderrTask = $proc.StandardError.ReadToEndAsync()

    $peakRamMb = 0.0
    $peakVramMb = 0.0
    while (-not $proc.HasExited) {
        $ws = Get-ProcessTreeRamMb -RootPid $proc.Id
        if ($ws -gt $peakRamMb) { $peakRamMb = $ws }
        $vram = Get-VramUsedMb
        if ($null -ne $vram -and $vram -gt $peakVramMb) { $peakVramMb = $vram }
        Start-Sleep -Milliseconds 500
    }
    $proc.WaitForExit()
    $sw.Stop()

    return [pscustomobject]@{
        ExitCode = $proc.ExitCode
        ElapsedMs = [int64]$sw.ElapsedMilliseconds
        PeakRamMb = [math]::Round($peakRamMb, 1)
        PeakVramMb = [math]::Round($peakVramMb, 1)
        Stdout = $stdoutTask.Result
        Stderr = $stderrTask.Result
    }
}

$Results = @()

foreach ($Mult in $Multipliers) {
    $MultNum = [double]($Mult -replace '[^0-9.]', '')
    $TargetFps = [math]::Round($SrcFps * $MultNum)

    # 1. Native Rust (DirectML / ORT)
    $NativeOut = Join-Path $WorkDir "bench_native_${Mult}.mp4"
    $NativeRes = Run-MeasuredCommand -FilePath $BlurBenchExe -ArgumentList @(
        "--input", $SlicePath,
        "--output", $NativeOut,
        "--mult", $Mult,
        "--backend", "ort_dml",
        "--model", $Model,
        "--gpu-type", "nvidia",
        "--codec", "h264"
    )
    if ($NativeRes.ExitCode -eq 0) {
        $j = $NativeRes.Stdout | ConvertFrom-Json
        $Results += [pscustomobject]@{
            Engine = "Native Rust ($($j.active_ep))"
            Multiplier = $Mult
            Status = "OK"
            ElapsedSec = [math]::Round($j.elapsed_ms / 1000.0, 2)
            OutputFps = $j.fps
            PeakRamMb = $NativeRes.PeakRamMb
            PeakVramMb = $NativeRes.PeakVramMb
            PipeOverheadPct = $j.pipe_overhead_pct
            Notes = "dec=$($j.decode_ms)ms interp=$($j.interp_ms)ms acc=$($j.accum_ms)ms enc=$($j.encode_ms)ms"
        }
    } else {
        $Results += [pscustomobject]@{
            Engine = "Native Rust"
            Multiplier = $Mult
            Status = "FAIL"
            ElapsedSec = [math]::Round($NativeRes.ElapsedMs / 1000.0, 2)
            OutputFps = 0
            PeakRamMb = $NativeRes.PeakRamMb
            PeakVramMb = $NativeRes.PeakVramMb
            PipeOverheadPct = $null
            Notes = $NativeRes.Stderr.Trim()
        }
    }

    # 2. VapourSynth (VSPipe + x1t_blur.py -> FFmpeg NVENC)
    if (Test-Path -LiteralPath $VsPipe) {
        $VsOut = Join-Path $WorkDir "bench_vs_${Mult}.mp4"
        $userPlugins = Join-Path $env:USERPROFILE ".x1t-hub\vs-plugins"
        $trtCache = Join-Path $env:USERPROFILE ".x1t-hub\trt-cache"
        $vsSettings = (@{
            blur = $true
            blur_amount = 1.0
            blur_output_fps = 60
            blur_weighting = "equal"
            blur_weighting_gaussian_std_dev = 2.0
            blur_weighting_gaussian_mean = 2.0
            blur_weighting_gaussian_bound = "[0.0, 2.0]"
            blur_gamma = 1.0
            interpolate = $true
            interpolated_fps = $Mult
            interpolation_method = "rife"
            pre_interpolate = $false
            pre_interpolated_fps = "2x"
            svp_interpolation_preset = "weak"
            svp_interpolation_algorithm = 13
            interpolation_blocksize = 8
            interpolation_mask_area = 50
            gpu_interpolation = $true
            rife_gpu_index = 0
            rife_model = (Join-Path $BlurLibDir "models\rife-v4.26_ensembleFalse")
            rife_backend = "ort_dml"
            rife_model_variant = "rife-v4.6"
            rife_fp16 = $true
            rife_ensemble = $false
            rife_scale = 1.0
            rife_num_streams = 2
            scene_detect = $true
            sc_threshold = 0.15
            deduplicate = $false
            deduplicate_range = 1
            deduplicate_threshold = 0.001
            deduplicate_method = "rife"
            timescale = $false
            input_timescale = 1.0
            output_timescale = 1.0
            output_timescale_audio_pitch = $false
            filters = $false
            brightness = 1.0
            contrast = 1.0
            saturation = 1.0
            gpu_decoding = $false
            manual_svp = $false
            super_string = ""
            vectors_string = ""
            smooth_string = ""
            debug = $false
            trt_cache_dir = $trtCache
            user_plugins_dir = $userPlugins
        } | ConvertTo-Json -Compress)

        $vsSettingsPath = Join-Path $WorkDir "vs_settings_${Mult}.json"
        [System.IO.File]::WriteAllText($vsSettingsPath, $vsSettings, [System.Text.UTF8Encoding]::new($false))
        $cmdLine = "`"$VsPipe`" -c y4m -a `"video_path=$SlicePath`" -a `"fps_num=$FpsNum`" -a `"fps_den=$FpsDen`" -a `"color_range=$ColorRange`" -a `"enable_lsmash=true`" -a `"blur_lib_dir=$BlurLibDir`" -a `"settings=@$vsSettingsPath`" `"$X1tBlurPy`" - | `"$Ffmpeg`" -y -hide_banner -loglevel error -f yuv4mpegpipe -i - -i `"$SlicePath`" -map 0:v:0 -map 1:a? -c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 18 -b:v 0 -pix_fmt yuv420p `"$VsOut`""
        # Pass settings JSON directly via Python-safe batch wrapper (VSPipe -a expects literal JSON)
        $vsBat = Join-Path $WorkDir "run_vs_${Mult}.bat"
        $escJson = $vsSettings -replace '%', '%%'
        $batBody = "@echo off`r`n`"$VsPipe`" -c y4m -a `"video_path=$SlicePath`" -a `"fps_num=$FpsNum`" -a `"fps_den=$FpsDen`" -a `"color_range=$ColorRange`" -a `"enable_lsmash=true`" -a `"blur_lib_dir=$BlurLibDir`" -a `"settings=$($escJson -replace '"','\"')`" `"$X1tBlurPy`" - | `"$Ffmpeg`" -y -hide_banner -loglevel error -f yuv4mpegpipe -i - -i `"$SlicePath`" -map 0:v:0 -map 1:a? -c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 18 -b:v 0 -pix_fmt yuv420p `"$VsOut`"`r`n"
        [System.IO.File]::WriteAllText($vsBat, $batBody, [System.Text.ASCIIEncoding]::new())
        $VsRes = Run-MeasuredCommand -FilePath "cmd.exe" -ArgumentList @("/d", "/c", $vsBat)
        $vsSec = [math]::Round($VsRes.ElapsedMs / 1000.0, 2)
        $vsFps = if ($vsSec -gt 0 -and $VsRes.ExitCode -eq 0) { [math]::Round($SrcFrames / $vsSec, 2) } else { 0 }
        $Results += [pscustomobject]@{
            Engine = "VapourSynth (ort_dml)"
            Multiplier = $Mult
            Status = if ($VsRes.ExitCode -eq 0) { "OK" } else { "FAIL" }
            ElapsedSec = $vsSec
            OutputFps = $vsFps
            PeakRamMb = $VsRes.PeakRamMb
            PeakVramMb = $VsRes.PeakVramMb
            PipeOverheadPct = $null
            Notes = if ($VsRes.ExitCode -eq 0) { "VSPipe -> FFmpeg NVENC" } else { $VsRes.Stderr.Trim() }
        }
    }

    # 3. SVFI (one_line_shot_args.exe --pipe-out -> FFmpeg tmix + NVENC)
    if (Test-Path -LiteralPath $SvfiOls) {
        $SvfiOut = Join-Path $WorkDir "bench_svfi_${Mult}.mp4"
        $SvfiIni = Join-Path $WorkDir "svfi_${Mult}.ini"
        $taskId = (Get-Random -Minimum 1000000000000 -Maximum 9999999999999).ToString()
        $iniText = @"
[General]
app_dir=$($SvfiDir -replace '\\', '\\')
input_fps=$SrcFps
target_fps=$TargetFps
is_exp_prior=false
vfi_algo=rife
vfi_model=official_4.26
use_vfi_gpu=0
use_vfi_fp16=true
use_rife_forward_ensemble=false
use_rife_auto_scale=false
rife_scale=1.00
is_no_scdet=false
scdet_threshold=15
remove_dup_mode=0
remove_dup_threshold=0.001
is_save_audio=false
is_save_subs=false
is_keep_cache=false
is_safe_fps=true
use_hwaccel_decode=false
is_no_dedup_render=true
is_rude_exit=true
dumb_mode=true
"@
        [System.IO.File]::WriteAllText($SvfiIni, $iniText, [System.Text.UTF8Encoding]::new($false))
        $blurFrames = [int][math]::Floor(($TargetFps / 60.0) * 1.0)
        if ($blurFrames % 2 -eq 0) { $blurFrames += 1 }
        $wStr = ((1..$blurFrames | ForEach-Object { (1.0 / $blurFrames).ToString("F6") }) -join " ")
        $svfiBat = Join-Path $WorkDir "run_svfi_${Mult}.bat"
        $svfiBatBody = "@echo off`r`n`"$SvfiOls`" -i `"$SlicePath`" --config `"$SvfiIni`" -t $taskId --pipe-out | `"$Ffmpeg`" -y -hide_banner -loglevel error -f yuv4mpegpipe -i - -i `"$SlicePath`" -map 0:v:0 -map 1:a? -vf `"tmix=frames=${blurFrames}:weights='$wStr',fps=60`" -c:v h264_nvenc -preset p4 -tune hq -rc vbr -cq 18 -b:v 0 -pix_fmt yuv420p `"$SvfiOut`"`r`n"
        [System.IO.File]::WriteAllText($svfiBat, $svfiBatBody, [System.Text.ASCIIEncoding]::new())
        $SvfiRes = Run-MeasuredCommand -FilePath "cmd.exe" -ArgumentList @("/d", "/c", $svfiBat) -WorkingDirectory $SvfiDir
        $svfiSec = [math]::Round($SvfiRes.ElapsedMs / 1000.0, 2)
        $svfiFps = if ($svfiSec -gt 0 -and $SvfiRes.ExitCode -eq 0) { [math]::Round($SrcFrames / $svfiSec, 2) } else { 0 }
        $Results += [pscustomobject]@{
            Engine = "SVFI (OLS pipe-out)"
            Multiplier = $Mult
            Status = if ($SvfiRes.ExitCode -eq 0) { "OK" } else { "FAIL" }
            ElapsedSec = $svfiSec
            OutputFps = $svfiFps
            PeakRamMb = $SvfiRes.PeakRamMb
            PeakVramMb = $SvfiRes.PeakVramMb
            PipeOverheadPct = $null
            Notes = if ($SvfiRes.ExitCode -eq 0) { "OLS --pipe-out -> FFmpeg tmix" } else { ($SvfiRes.Stderr + "`n" + $SvfiRes.Stdout).Trim() }
        }
    }
}

$Results | Format-Table -AutoSize
$OutJson = Join-Path $WorkDir "blur-bench-results.json"
$Results | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $OutJson -Encoding UTF8
Write-Host "Saved benchmark JSON to $OutJson"
