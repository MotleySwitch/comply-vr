<#
.SYNOPSIS
    Packages COMPLY // VR into a self-contained Windows distributable .zip archive.
.DESCRIPTION
    Supports two release variants:
      - full       : OpenXR + Desktop + Symphonia Audio + FFmpeg Video (bundles required LGPL FFmpeg DLLs)
      - audio-only : Standalone pure-Rust build (Desktop + Symphonia Audio, zero external FFmpeg DLLs)
.EXAMPLE
    ./scripts/package-windows.ps1 -Variant audio-only
.EXAMPLE
    ./scripts/package-windows.ps1 -Variant full -FfmpegBinDir "C:\ffmpeg\bin" -EnableOpenXr
#>
[CmdletBinding()]
param(
    [ValidateSet("audio-only", "full")]
    [string]$Variant = "audio-only",

    [ValidateSet("release", "debug")]
    [string]$Profile = "release",

    [switch]$EnableOpenXr,

    [string]$FfmpegBinDir = $env:FFMPEG_BIN_DIR,

    [string]$OutDir = "dist",

    [switch]$SkipBuild,

    [switch]$Offline
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $RepoRoot

try {
    $features = @("desktop", "audio-symphonia")
    if ($EnableOpenXr) {
        $features += "openxr"
    }
    if ($Variant -eq "full") {
        $features += "video-ffmpeg"
    }
    $featureList = $features -join ","

    if (-not $SkipBuild) {
        $cargoArgs = @(
            "build",
            "-p", "comply_app",
            "--no-default-features",
            "--features", $featureList
        )
        if ($Profile -eq "release") {
            $cargoArgs += "--release"
        }
        if ($Offline) {
            $cargoArgs += "--offline"
        }
        Write-Host "[COMPLY // VR] Building Windows package ($Variant / $Profile, features: $featureList)..."
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    }

    $binPath = Join-Path $RepoRoot "target\$Profile\comply-vr.exe"
    if (-not (Test-Path $binPath)) {
        throw "Compiled binary not found at $binPath"
    }

    $xrTag = if ($EnableOpenXr) { "pcvr" } else { "desktop" }
    $stageName = "comply-vr-windows-x64-$Variant-$xrTag"
    $distRoot = Join-Path $RepoRoot $OutDir
    $stageDir = Join-Path $distRoot $stageName
    $zipPath = Join-Path $distRoot "$stageName.zip"

    if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

    # 1. Binary & shaders/assets
    Copy-Item -Path $binPath -Destination (Join-Path $stageDir "comply-vr.exe")
    Copy-Item -Recurse -Path (Join-Path $RepoRoot "assets") -Destination (Join-Path $stageDir "assets")

    # 2. Documentation & notices
    foreach ($doc in @("README.md", "THIRD_PARTY_NOTICES.md", "LICENSE", "LICENSE-MIT", "LICENSE-APACHE")) {
        $docPath = Join-Path $RepoRoot $doc
        if (Test-Path $docPath) {
            Copy-Item -Path $docPath -Destination (Join-Path $stageDir $doc)
        }
    }

    # 3. Convenience launcher scripts (desktop simulator & VR launch)
    @"
@echo off
cd /d "%~dp0"
start "" "%~dp0comply-vr.exe" --desktop %*
"@ | Set-Content -Encoding ASCII -Path (Join-Path $stageDir "Launch-Desktop.bat")

    if ($EnableOpenXr) {
        @"
@echo off
cd /d "%~dp0"
start "" "%~dp0comply-vr.exe" %*
"@ | Set-Content -Encoding ASCII -Path (Join-Path $stageDir "Launch-VR.bat")
    }

    # 4. Bundle LGPL FFmpeg shared DLLs for full video builds so end-users need zero manual installs.
    if ($Variant -eq "full") {
        $candidateDirs = @()
        if ($FfmpegBinDir) { $candidateDirs += $FfmpegBinDir }
        if ($env:FFMPEG_DIR) { $candidateDirs += (Join-Path $env:FFMPEG_DIR "bin") }
        $candidateDirs += ($env:PATH -split ";" | Where-Object { $_ -and (Test-Path $_) })

        $requiredPatterns = @("avcodec-*.dll", "avformat-*.dll", "avutil-*.dll", "swscale-*.dll", "swresample-*.dll")
        $bundledCount = 0
        foreach ($pattern in $requiredPatterns) {
            $found = $null
            foreach ($dir in $candidateDirs) {
                $match = Get-ChildItem -Path $dir -Filter $pattern -File -ErrorAction SilentlyContinue | Select-Object -First 1
                if ($match) {
                    $found = $match
                    break
                }
            }
            if (-not $found) {
                throw "Required FFmpeg LGPL DLL matching '$pattern' not found. Pass -FfmpegBinDir <path-to-ffmpeg-bin>."
            }
            Copy-Item -Path $found.FullName -Destination (Join-Path $stageDir $found.Name)
            $bundledCount++
        }
        Write-Host "[COMPLY // VR] Bundled $bundledCount LGPL FFmpeg shared libraries into staging directory."
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $stageDir,
        $zipPath,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $false
    )
    Write-Host "[COMPLY // VR] Created Windows release archive: $zipPath"
}
finally {
    Pop-Location
}
