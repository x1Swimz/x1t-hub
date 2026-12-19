[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Repo = "x1Swimzft/x1t-hub",
    [string]$Notes = "",
    [switch]$SkipBuild,
    [switch]$DryRun
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$TauriConfPath = Join-Path $RepoRoot "src-tauri\tauri.conf.json"
$TauriConf = Get-Content -Raw -Path $TauriConfPath | ConvertFrom-Json

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = [string]$TauriConf.version
}
$Version = $Version.Trim().TrimStart("v")
if ([string]::IsNullOrWhiteSpace($Version)) {
    throw "Unable to determine release version from -Version or src-tauri/tauri.conf.json"
}
$Tag = "v$Version"

if (-not $DryRun -and [string]::IsNullOrWhiteSpace($env:CODEBERG_TOKEN)) {
    throw "CODEBERG_TOKEN environment variable is required (pass -DryRun to preview without uploading)."
}

$Pubkey = [string]$TauriConf.plugins.updater.pubkey
if ([string]::IsNullOrWhiteSpace($Pubkey) -or $Pubkey -match "REPLACE_WITH|<|>") {
    if ($DryRun) {
        Write-Warning "Updater pubkey in src-tauri/tauri.conf.json is still a placeholder. Run 'npx tauri signer generate' before signing a live release."
    } else {
        throw "Updater pubkey in src-tauri/tauri.conf.json is not configured. Run 'npx tauri signer generate' and set plugins.updater.pubkey first."
    }
}

Push-Location $RepoRoot
try {
    if (-not $SkipBuild -and -not $DryRun) {
        if ([string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)) {
            throw "TAURI_SIGNING_PRIVATE_KEY environment variable is required to sign Tauri updater artifacts."
        }
        Write-Host "Building signed Tauri release for $Tag..." -ForegroundColor Cyan
        $procs = Get-Process -Name "x1t-hub" -ErrorAction SilentlyContinue
        if ($procs) {
            $procs | Stop-Process -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 800
        }
        npm run tauri build
        if ($LASTEXITCODE -ne 0) {
            throw "npm run tauri build failed with exit code $LASTEXITCODE"
        }
    }

    $NsisDir = Join-Path $RepoRoot "src-tauri\target\release\bundle\nsis"
    $ProductName = [string]$TauriConf.productName
    $InstallerName = "${ProductName}_${Version}_x64-setup.exe"
    $InstallerPath = Join-Path $NsisDir $InstallerName
    $SigPath = "$InstallerPath.sig"

    if (-not (Test-Path $InstallerPath)) {
        if ($DryRun) {
            Write-Warning "Installer not found at $InstallerPath (using dry-run placeholder size/paths)."
        } else {
            throw "Installer not found at $InstallerPath. Run without -SkipBuild first."
        }
    }

    if (Test-Path $SigPath) {
        $Signature = (Get-Content -Raw -Path $SigPath).Trim()
    } elseif ($DryRun) {
        $Signature = "<DRY_RUN_PLACEHOLDER_SIGNATURE>"
    } else {
        throw "Updater signature file not found at $SigPath. Ensure bundle.createUpdaterArtifacts is true and TAURI_SIGNING_PRIVATE_KEY is set."
    }

    if ([string]::IsNullOrWhiteSpace($Notes)) {
        $Notes = "X1T Hub $Tag"
    }

    $EscapedInstallerName = [System.Uri]::EscapeDataString($InstallerName)
    $DownloadUrl = "https://codeberg.org/$Repo/releases/download/$Tag/$EscapedInstallerName"
    $PubDate = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")

    $LatestObj = [ordered]@{
        version   = $Tag
        notes     = $Notes
        pub_date  = $PubDate
        platforms = [ordered]@{
            "windows-x86_64" = [ordered]@{
                signature = $Signature
                url       = $DownloadUrl
            }
        }
    }
    $LatestJsonText = $LatestObj | ConvertTo-Json -Depth 5
    $LatestJsonPath = Join-Path $NsisDir "latest.json"

    if ($DryRun) {
        Write-Host ""
        Write-Host "=== DryRun: Codeberg Release Preview ===" -ForegroundColor Yellow
        Write-Host "Repo         : $Repo"
        Write-Host "Tag          : $Tag"
        Write-Host "Installer    : $InstallerPath"
        Write-Host "Signature    : $SigPath"
        Write-Host "API Base     : https://codeberg.org/api/v1/repos/$Repo/releases"
        Write-Host "latest.json  :"
        Write-Host $LatestJsonText
        return
    }

    New-Item -ItemType Directory -Force -Path $NsisDir | Out-Null
    [System.IO.File]::WriteAllText($LatestJsonPath, $LatestJsonText, (New-Object System.Text.UTF8Encoding($false)))

    $ApiBase = "https://codeberg.org/api/v1/repos/$Repo"
    $Headers = @{
        Authorization = "token $($env:CODEBERG_TOKEN.Trim())"
        Accept        = "application/json"
    }

    $Release = $null
    try {
        $Release = Invoke-RestMethod -Method Get -Uri "$ApiBase/releases/tags/$Tag" -Headers $Headers
        Write-Host "Found existing release #$($Release.id) for tag $Tag" -ForegroundColor Cyan
    } catch {
        $StatusCode = $null
        if ($_.Exception.Response -and $_.Exception.Response.StatusCode) {
            $StatusCode = [int]$_.Exception.Response.StatusCode
        }
        if ($StatusCode -ne 404) {
            throw
        }
    }

    if (-not $Release) {
        $CreateBody = @{
            tag_name         = $Tag
            target_commitish = "main"
            name             = "$ProductName $Tag"
            body             = $Notes
            draft            = $false
            prerelease       = $false
        } | ConvertTo-Json
        $Release = Invoke-RestMethod -Method Post -Uri "$ApiBase/releases" -Headers $Headers -ContentType "application/json; charset=utf-8" -Body $CreateBody
        Write-Host "Created Codeberg release #$($Release.id) for $Tag" -ForegroundColor Green
    }

    $ReleaseId = $Release.id
    $ExistingAssets = Invoke-RestMethod -Method Get -Uri "$ApiBase/releases/$ReleaseId/assets" -Headers $Headers

    Add-Type -AssemblyName System.Net.Http
    $Http = New-Object System.Net.Http.HttpClient
    $Http.Timeout = [TimeSpan]::FromMinutes(15)
    $Http.DefaultRequestHeaders.Add("Authorization", "token $($env:CODEBERG_TOKEN.Trim())")

    try {
        foreach ($FilePath in @($InstallerPath, $LatestJsonPath)) {
            $AssetName = [System.IO.Path]::GetFileName($FilePath)
            $OldAsset = $ExistingAssets | Where-Object { $_.name -eq $AssetName } | Select-Object -First 1
            if ($OldAsset) {
                Write-Host "Replacing existing asset '$AssetName' (id $($OldAsset.id))..." -ForegroundColor Yellow
                Invoke-RestMethod -Method Delete -Uri "$ApiBase/releases/$ReleaseId/assets/$($OldAsset.id)" -Headers $Headers | Out-Null
            }

            $UploadUri = "$ApiBase/releases/$ReleaseId/assets?name=$([System.Uri]::EscapeDataString($AssetName))"
            $Multipart = New-Object System.Net.Http.MultipartFormDataContent
            $FileStream = [System.IO.File]::OpenRead($FilePath)
            try {
                $StreamContent = New-Object System.Net.Http.StreamContent($FileStream)
                $StreamContent.Headers.ContentType = [System.Net.Http.Headers.MediaTypeHeaderValue]::Parse("application/octet-stream")
                $Multipart.Add($StreamContent, "attachment", $AssetName)
                $Resp = $Http.PostAsync($UploadUri, $Multipart).GetAwaiter().GetResult()
                $RespBody = $Resp.Content.ReadAsStringAsync().GetAwaiter().GetResult()
                if (-not $Resp.IsSuccessStatusCode) {
                    throw "Failed to upload asset '$AssetName' (HTTP $([int]$Resp.StatusCode)): $RespBody"
                }
                Write-Host "Uploaded '$AssetName' to release #$ReleaseId" -ForegroundColor Green
            } finally {
                $FileStream.Dispose()
                $Multipart.Dispose()
            }
        }
    } finally {
        $Http.Dispose()
    }

    Write-Host ""
    Write-Host "Published $Tag to https://codeberg.org/$Repo/releases/tag/$Tag" -ForegroundColor Green
} finally {
    Pop-Location
}
