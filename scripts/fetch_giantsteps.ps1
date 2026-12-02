<#
.SYNOPSIS
    Downloads the GiantSteps datasets for the stratum-dsp benchmark.

.DESCRIPTION
    Clones the annotation repositories and downloads the audio previews from the dataset
    authors' mirror at JKU (the original Beatport host no longer serves them). Every file is
    checked against the dataset's md5 list. Files that already verify are skipped, so the script
    can be re-run to resume or repair a download.

    Datasets:
      key      GiantSteps Key, 604 tracks. The key test set.
      tempo    GiantSteps Tempo, 664 tracks. The tempo test set.
      mtg-key  GiantSteps MTG Key, 1,486 tracks (about 2.1 GB). The development set used to
               tune key detection. Not needed to reproduce the published results.
      mtg-tempo  Tapped tempos (Schreiber & Mueller 2018) for 1,159 of the MTG Key tracks, from
               the tempo_eval repository at a pinned commit. The development set used to tune
               the tempo octave choice. Uses the mtg-key audio, so fetch mtg-key as well.

    Nothing here is committed: the default data folder (.bench-data) is git-ignored.
    Key and tempo annotations: CC BY-SA 4.0. The MTG Key repository declares no licence, so use
    it locally only. MTG Tempo annotations: from tempo_eval (ISC licence); its README says
    they were meant for training and have not been verified. Audio: copyright of the rights
    holders, for research use.

.PARAMETER DataDir
    Where to put the data. Default: .bench-data in the repository root.

.PARAMETER Datasets
    Which datasets to fetch: key, tempo, mtg-key, mtg-tempo. Default: key, tempo.
    Several names are separated by commas.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\fetch_giantsteps.ps1

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\fetch_giantsteps.ps1 -Datasets mtg-key,mtg-tempo
#>
param(
    [string]$DataDir = (Join-Path (Split-Path -Parent $PSScriptRoot) ".bench-data"),
    [string[]]$Datasets = @("key", "tempo")
)

$ErrorActionPreference = "Stop"

# With powershell -File, "-Datasets mtg-key,mtg-tempo" arrives as one string (-File does not
# build arrays), so split on commas here instead of relying on ValidateSet.
$Datasets = @($Datasets | ForEach-Object { $_ -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
foreach ($name in $Datasets) {
    if (@("key", "tempo", "mtg-key", "mtg-tempo") -notcontains $name) {
        Write-Error "Unknown dataset '$name'. Use key, tempo, mtg-key or mtg-tempo."
        exit 1
    }
}
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest is very slow with the progress bar on
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Jku = "https://www.cp.jku.at/datasets/giantsteps/"
$Known = @{
    "key"     = @{ Repo = "https://github.com/GiantSteps/giantsteps-key-dataset.git";     Mirror = "${Jku}backup/" }
    "tempo"   = @{ Repo = "https://github.com/GiantSteps/giantsteps-tempo-dataset.git";   Mirror = "${Jku}backup/" }
    "mtg-key" = @{ Repo = "https://github.com/GiantSteps/giantsteps-mtg-key-dataset.git"; Mirror = "${Jku}mtg_key_backup/" }
}

# MTG Tempo: two files from tempo_eval at a pinned commit, each checked against its SHA-256.
$MtgTempoCommit = "57e3eb22d21686b649f5e828816218953f95d788"
$MtgTempoBase = "https://raw.githubusercontent.com/tempoeval/tempo_eval/$MtgTempoCommit/annotations/references/giantsteps_mtg_key/schreiber2018/"
$MtgTempoFiles = [ordered]@{
    "giantsteps_mtg_tempo.tsv" = "10019ceb8b4d5af54eb7cf9198f21327a1a6a14914f45bf02d810f2501eafd7d"
    "README.md"                = "9cc102837be10e2a22111c5f8c46ab0e15092df0a95e235838f528b708318fab"
}

function Get-MtgTempo([string]$Dir) {
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
    foreach ($file in $MtgTempoFiles.Keys) {
        $want = $MtgTempoFiles[$file]
        $out = Join-Path $Dir $file
        if ((Test-Path -LiteralPath $out) -and ((Get-FileHash -Algorithm SHA256 -LiteralPath $out).Hash.ToLower() -eq $want)) {
            continue
        }
        Invoke-WebRequest -UseBasicParsing -UserAgent "stratum-dsp-benchmark" -Uri "$MtgTempoBase$file" -OutFile $out
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $out).Hash.ToLower() -ne $want) {
            Remove-Item -LiteralPath $out -Force
            Write-Error "mtg-tempo: $file does not match its SHA-256; not kept."
            exit 1
        }
    }
    Set-Content -LiteralPath (Join-Path $Dir "COMMIT") -Value $MtgTempoCommit -Encoding Ascii
    Write-Host "mtg-tempo: annotations at $($MtgTempoCommit.Substring(0, 7))"
    if (-not (Test-Path -LiteralPath (Join-Path $DataDir "mtg-key/audio"))) {
        Write-Warning "mtg-tempo uses the mtg-key audio, which is not here yet. Fetch it with -Datasets mtg-key."
    }
}

if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    Write-Error "git is required to fetch the annotations."
    exit 1
}
New-Item -ItemType Directory -Force -Path $DataDir | Out-Null

$totalFailed = 0
foreach ($name in $Datasets) {
    if ($name -eq "mtg-tempo") {
        Get-MtgTempo (Join-Path $DataDir $name)
        continue
    }
    $ds = $Known[$name]
    $dir = Join-Path $DataDir $name
    # -LiteralPath throughout: a data folder whose path contains [ or ] would otherwise be
    # read as a wildcard pattern (1.3.0 review finding 19).
    if (-not (Test-Path -LiteralPath (Join-Path $dir "md5"))) {
        Write-Host "Cloning $($ds.Repo) ..."
        git clone --quiet --depth 1 $ds.Repo $dir
        if ($LASTEXITCODE -ne 0) {
            Write-Error "git clone failed for $($ds.Repo)"
            exit 1
        }
    }

    $audioDir = Join-Path $dir "audio"
    New-Item -ItemType Directory -Force -Path $audioDir | Out-Null

    $downloaded = 0
    $present = 0
    $failed = 0
    $md5Files = @(Get-ChildItem -LiteralPath (Join-Path $dir "md5") -Filter "*.md5")
    if ($md5Files.Count -eq 0) {
        Write-Error "No .md5 files in $(Join-Path $dir 'md5'). Delete $dir and re-run the script."
        exit 1
    }
    foreach ($md5File in $md5Files) {
        $id = [IO.Path]::GetFileNameWithoutExtension($md5File.Name)   # e.g. 1004923.LOFI
        $want = ((Get-Content -Raw -LiteralPath $md5File.FullName).Trim().Split(" ")[0]).ToLower()
        $out = Join-Path $audioDir "$id.mp3"

        if ((Test-Path -LiteralPath $out) -and ((Get-FileHash -Algorithm MD5 -LiteralPath $out).Hash.ToLower() -eq $want)) {
            $present++
            continue
        }

        $ok = $false
        foreach ($attempt in 1..3) {
            try {
                Invoke-WebRequest -UseBasicParsing -UserAgent "stratum-dsp-benchmark" -Uri "$($ds.Mirror)$id.mp3" -OutFile $out
                if ((Get-FileHash -Algorithm MD5 -LiteralPath $out).Hash.ToLower() -eq $want) {
                    $ok = $true
                    break
                }
            } catch {
                # retried below
            }
            Start-Sleep -Seconds 2
        }

        if ($ok) {
            $downloaded++
        } else {
            $failed++
            Write-Warning "failed: $name $id"
            if (Test-Path -LiteralPath $out) { Remove-Item -LiteralPath $out -Force }
        }
    }

    Write-Host "${name}: downloaded=$downloaded already_present=$present failed=$failed (of $($md5Files.Count))"
    $totalFailed += $failed
}

if ($totalFailed -gt 0) {
    Write-Error "$totalFailed file(s) failed. Re-run the script to retry."
    exit 1
}
Write-Host "GiantSteps data ready in $DataDir"
