<#
.SYNOPSIS
    Generates deterministic synthetic MP4 fixtures and a 10 MB binary payload for x1t-hub benchmarks.
#>
[CmdletBinding()]
param(
    [switch]$Force,
    [string]$FfmpegPath = ""
)

$ErrorActionPreference = "Stop"

function Resolve-Ffmpeg {
    param([string]$Explicit)
    if ($Explicit -and (Test-Path -LiteralPath $Explicit)) {
        return (Resolve-Path -LiteralPath $Explicit).Path
    }
    if ($env:FFMPEG_BIN -and (Test-Path -LiteralPath $env:FFMPEG_BIN)) {
        return (Resolve-Path -LiteralPath $env:FFMPEG_BIN).Path
    }
    $candidates = @(
        (Join-Path $PSScriptRoot "..\sidecars\bin\ffmpeg.exe")
    )
    foreach ($cand in $candidates) {
        if (Test-Path -LiteralPath $cand) {
            return (Resolve-Path -LiteralPath $cand).Path
        }
    }
    $cmd = Get-Command ffmpeg -ErrorAction SilentlyContinue
    if ($cmd) {
        return $cmd.Source
    }
    throw "ffmpeg not found. Set FFMPEG_BIN, pass -FfmpegPath, or place ffmpeg.exe in sidecars\bin\."
}

$ffmpeg = Resolve-Ffmpeg -Explicit $FfmpegPath
$fixturesDir = Join-Path $PSScriptRoot "fixtures"
New-Item -ItemType Directory -Path $fixturesDir -Force | Out-Null

Write-Host "Using ffmpeg: $ffmpeg"
Write-Host "Output dir:   $fixturesDir"

$specs = @(
    @{ Name = "small_720p_3s.mp4";    Width = 1280; Height = 720;  Duration = 3  },
    @{ Name = "medium_1080p_15s.mp4"; Width = 1920; Height = 1080; Duration = 15 },
    @{ Name = "large_1080p_45s.mp4";  Width = 1920; Height = 1080; Duration = 45 }
)

foreach ($spec in $specs) {
    $outPath = Join-Path $fixturesDir $spec.Name
    if (-not $Force -and (Test-Path -LiteralPath $outPath) -and ((Get-Item -LiteralPath $outPath).Length -gt 0)) {
        Write-Host "[skip] $($spec.Name) already exists"
        continue
    }

    $tmpPath = Join-Path $fixturesDir ($spec.Name + ".tmp.mp4")
    if (Test-Path -LiteralPath $tmpPath) {
        Remove-Item -LiteralPath $tmpPath -Force
    }

    Write-Host "[gen]  $($spec.Name) ($($spec.Width)x$($spec.Height), $($spec.Duration)s, 60fps H.264 + AAC 48kHz stereo)..."
    $vSrc = "testsrc2=size=$($spec.Width)x$($spec.Height):rate=60:duration=$($spec.Duration)"
    $aSrc = "sine=frequency=440:sample_rate=48000:duration=$($spec.Duration)"

    $ffArgs = @(
        "-hide_banner", "-loglevel", "error", "-y",
        "-f", "lavfi", "-i", $vSrc,
        "-f", "lavfi", "-i", $aSrc,
        "-ac", "2",
        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-r", "60",
        "-preset", "fast", "-crf", "23", "-threads", "1",
        "-c:a", "aac", "-ar", "48000", "-ac", "2", "-b:a", "128k",
        "-map_metadata", "-1",
        "-fflags", "+bitexact", "-flags", "+bitexact",
        "-movflags", "+faststart",
        $tmpPath
    )

    & $ffmpeg @ffArgs
    if ($LASTEXITCODE -ne 0) {
        if (Test-Path -LiteralPath $tmpPath) { Remove-Item -LiteralPath $tmpPath -Force }
        throw "ffmpeg failed generating $($spec.Name) (exit $LASTEXITCODE)"
    }
    Move-Item -LiteralPath $tmpPath -Destination $outPath -Force
    $sizeMb = [math]::Round((Get-Item -LiteralPath $outPath).Length / 1MB, 2)
    Write-Host "[ok]   $($spec.Name) ($sizeMb MB)"
}

$binPath = Join-Path $fixturesDir "payload_10mb.bin"
$expectedBytes = 10 * 1024 * 1024
if (-not $Force -and (Test-Path -LiteralPath $binPath) -and ((Get-Item -LiteralPath $binPath).Length -eq $expectedBytes)) {
    Write-Host "[skip] payload_10mb.bin already exists"
} else {
    Write-Host "[gen]  payload_10mb.bin ($expectedBytes bytes)..."
    $block = New-Object byte[] 4096
    for ($i = 0; $i -lt 4096; $i++) {
        $block[$i] = [byte]((($i * 131) + 17) -band 0xFF)
    }
    $tmpBin = $binPath + ".tmp"
    $fs = [System.IO.File]::Open($tmpBin, [System.IO.FileMode]::Create, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
    try {
        for ($n = 0; $n -lt 2560; $n++) {
            $fs.Write($block, 0, 4096)
        }
    } finally {
        $fs.Dispose()
    }
    Move-Item -LiteralPath $tmpBin -Destination $binPath -Force
    Write-Host "[ok]   payload_10mb.bin (10.00 MB)"
}

Write-Host "Fixtures ready in $fixturesDir"
