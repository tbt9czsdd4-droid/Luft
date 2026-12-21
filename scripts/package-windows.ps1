#Requires -Version 5.1
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Target = "",
    [switch]$SkipBuild
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $RootDir

try {
    if (-not $Version) {
        $cargoToml = Get-Content -Path (Join-Path $RootDir "Cargo.toml") -Raw
        $match = [regex]::Match($cargoToml, '(?m)^version\s*=\s*"([^"]+)"')
        if (-not $match.Success) {
            throw "Could not determine version from Cargo.toml"
        }
        $Version = $match.Groups[1].Value
    }

    if ($Target) {
        $Arch = ($Target -split "-")[0]
        $BinPath = Join-Path $RootDir "target\$Target\release\luft.exe"
    } else {
        $Arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x86_64" }
        $BinPath = Join-Path $RootDir "target\release\luft.exe"
    }

    if (-not $SkipBuild) {
        if ($Target) {
            & cargo build --release -p luft --target $Target
        } else {
            & cargo build --release -p luft
        }
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    }

    if (-not (Test-Path $BinPath -PathType Leaf)) {
        throw "Release binary not found at $BinPath"
    }

    $PkgName = "luft-$Version-windows-$Arch"
    $DistDir = Join-Path $RootDir "dist"
    $StageDir = Join-Path $DistDir $PkgName
    $ArchivePath = Join-Path $DistDir "$PkgName.zip"

    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    if (Test-Path $ArchivePath) { Remove-Item -Force $ArchivePath }

    New-Item -ItemType Directory -Path (Join-Path $StageDir "assets") -Force | Out-Null

    Copy-Item -Path $BinPath -Destination (Join-Path $StageDir "luft.exe")
    Copy-Item -Path (Join-Path $RootDir "assets\pieces") -Destination (Join-Path $StageDir "assets\pieces") -Recurse
    Copy-Item -Path (Join-Path $RootDir "assets\boards") -Destination (Join-Path $StageDir "assets\boards") -Recurse
    Copy-Item -Path (Join-Path $RootDir "assets\models") -Destination (Join-Path $StageDir "assets\models") -Recurse
    Copy-Item -Path (Join-Path $RootDir "assets\openings") -Destination (Join-Path $StageDir "assets\openings") -Recurse
    Copy-Item -Path (Join-Path $RootDir "assets\licenses") -Destination (Join-Path $StageDir "assets\licenses") -Recurse

    if (-not (Test-Path (Join-Path $StageDir "assets\models\chess_piece_cnn_v1.lvis") -PathType Leaf) -or
        -not (Test-Path (Join-Path $StageDir "assets\models\LICENSE") -PathType Leaf)) {
        throw "Bundled vision model or LICENSE missing from staged assets\models"
    }
    foreach ($vol in @("a", "b", "c", "d", "e")) {
        if (-not (Test-Path (Join-Path $StageDir "assets\openings\$vol.tsv") -PathType Leaf)) {
            throw "Bundled ECO opening volume $vol.tsv missing from staged assets\openings"
        }
    }
    if (-not (Test-Path (Join-Path $StageDir "assets\openings\LICENSE") -PathType Leaf) -or
        -not (Test-Path (Join-Path $StageDir "assets\licenses\CC0-1.0.txt") -PathType Leaf)) {
        throw "Bundled ECO openings LICENSE or CC0-1.0.txt missing from staged assets"
    }
    Copy-Item -Path (Join-Path $RootDir "LICENSE") -Destination (Join-Path $StageDir "LICENSE")
    Copy-Item -Path (Join-Path $RootDir "README.md") -Destination (Join-Path $StageDir "README.md")

    Compress-Archive -Path $StageDir -DestinationPath $ArchivePath -CompressionLevel Optimal
    Remove-Item -Recurse -Force $StageDir

    Write-Host "Created $ArchivePath"
}
finally {
    Pop-Location
}
