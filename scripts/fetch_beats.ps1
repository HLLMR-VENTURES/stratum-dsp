<#
.SYNOPSIS
    Downloads the beat-tracking datasets for the stratum-dsp beat benchmark.

.DESCRIPTION
    Clones the annotation repositories (pinned to the commits the published results used) and
    downloads and unpacks the audio archives. Each archive is checked against a SHA-256 hash.
    An archive that already verifies is not downloaded again, so the script can be re-run.

    Datasets:
      ballroom  Ballroom (ISMIR 2004), 698 excerpts of 30 s, 1.45 GB. Development set: the
                beat tracker's settings were chosen on it.
      gtzan     GTZAN, 1,000 excerpts of 30 s in 10 genres, 1.23 GB. Test set: reported only.

    Nothing here is committed: the default data folder (.bench-data) is git-ignored.
    Neither annotation repository declares a licence, so use them locally only.
    Audio: copyright of the rights holders, for research use.

    Needs git, and tar.exe (included in Windows 10 1803 and later).

.PARAMETER DataDir
    Where to put the data. Default: .bench-data in the repository root.

.PARAMETER Datasets
    Which datasets to fetch: ballroom, gtzan. Default: both.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\fetch_beats.ps1

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\fetch_beats.ps1 -Datasets ballroom
#>
param(
    [string]$DataDir = (Join-Path (Split-Path -Parent $PSScriptRoot) ".bench-data"),
    [ValidateSet("ballroom", "gtzan")]
    [string[]]$Datasets = @("ballroom", "gtzan")
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest is very slow with the progress bar on
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Known = @{
    "ballroom" = @{
        Repo     = "https://github.com/CPJKU/BallroomAnnotations.git"
        Commit   = "1db08914a8ae15edb01f104046e30bad88effe67"
        Url      = "http://mtg.upf.edu/ismir2004/contest/tempoContest/data1.tar.gz"
        Archive  = "ballroom_data1.tar.gz"
        Sha256   = "e2f85f5ac230523498ca3b9addf225de19f1d4d1cb7d8724a40bc0044b7c5947"
        Unpacked = "BallroomData"
        Files    = 698
    }
    "gtzan"    = @{
        Repo     = "https://github.com/TempoBeatDownbeat/gtzan_tempo_beat.git"
        Commit   = "fd9cafdebb6426fee41c3718791be61306323dd7"
        Url      = "https://huggingface.co/datasets/marsyas/gtzan/resolve/main/data/genres.tar.gz"
        Archive  = "gtzan_genres.tar.gz"
        Sha256   = "b28cc067ff6199bd826f5d1a6931458586d64acae7f44b2e882b7a97af057531"
        Unpacked = "genres"
        Files    = 1000
    }
}

foreach ($tool in @("git", "tar")) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        Write-Error "$tool is required."
        exit 1
    }
}
$dlDir = Join-Path $DataDir "dl"
New-Item -ItemType Directory -Force -Path $dlDir | Out-Null

function Test-Archive([string]$Path, [string]$Sha256) {
    if (-not (Test-Path -LiteralPath $Path)) { return $false }
    return ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLower() -eq $Sha256)
}

foreach ($name in $Datasets) {
    $ds = $Known[$name]
    $dir = Join-Path $DataDir $name
    $annDir = Join-Path $dir "annotations"

    # Annotations, pinned.
    if (-not (Test-Path -LiteralPath (Join-Path $annDir ".git"))) {
        Write-Host "Cloning $($ds.Repo) ..."
        git clone --quiet $ds.Repo $annDir
        if ($LASTEXITCODE -ne 0) { Write-Error "git clone failed for $($ds.Repo)"; exit 1 }
    }
    git -C $annDir fetch --quiet origin
    git -C $annDir checkout --quiet $ds.Commit
    if ($LASTEXITCODE -ne 0) { Write-Error "could not check out $($ds.Commit) in $annDir"; exit 1 }

    # Audio archive.
    $archive = Join-Path $dlDir $ds.Archive
    if (-not (Test-Archive $archive $ds.Sha256)) {
        Write-Host "Downloading $($ds.Url) ..."
        $ok = $false
        foreach ($attempt in 1..3) {
            try {
                Invoke-WebRequest -UseBasicParsing -UserAgent "stratum-dsp-benchmark" -Uri $ds.Url -OutFile $archive
                if (Test-Archive $archive $ds.Sha256) { $ok = $true; break }
                Write-Warning "${name}: checksum mismatch (attempt $attempt)"
            } catch {
                Write-Warning "${name}: download failed (attempt $attempt): $($_.Exception.Message)"
            }
            Start-Sleep -Seconds 5
        }
        if (-not $ok) { Write-Error "${name}: could not download a verified archive"; exit 1 }
    }

    # Unpack into <dataset>/audio. macOS metadata files (._*) in the GTZAN archive are skipped.
    $audioDir = Join-Path $dir "audio"
    $have = 0
    if (Test-Path -LiteralPath $audioDir) {
        $have = @(Get-ChildItem -LiteralPath $audioDir -Recurse -Filter "*.wav" |
            Where-Object { -not $_.Name.StartsWith("._") }).Count
    }
    if ($have -ne $ds.Files) {
        Write-Host "Unpacking $($ds.Archive) ..."
        if (Test-Path -LiteralPath $audioDir) { Remove-Item -LiteralPath $audioDir -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $audioDir | Out-Null
        tar -xzf $archive -C $audioDir --exclude "._*"
        if ($LASTEXITCODE -ne 0) { Write-Error "${name}: tar failed"; exit 1 }
        $have = @(Get-ChildItem -LiteralPath $audioDir -Recurse -Filter "*.wav" |
            Where-Object { -not $_.Name.StartsWith("._") }).Count
        if ($have -ne $ds.Files) {
            Write-Error "${name}: expected $($ds.Files) .wav files after unpacking, found $have"
            exit 1
        }
    }
    Write-Host "${name}: $have audio files, annotations at $($ds.Commit.Substring(0, 7))"
}
Write-Host "Beat data ready in $DataDir"
