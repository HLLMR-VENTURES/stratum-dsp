<#
.SYNOPSIS
    Downloads the GiantSteps Key and GiantSteps Tempo datasets for the stratum-dsp benchmark.

.DESCRIPTION
    Clones the two annotation repositories and downloads the audio previews (about 1.9 GB of
    MP3) from the dataset authors' mirror at JKU (the original Beatport host no longer serves
    them). Every file is checked against the dataset's md5 list. Files that already verify are
    skipped, so the script can be re-run to resume or repair a download.

    Nothing here is committed: the default data folder (.bench-data) is git-ignored.
    Annotations: CC BY-SA 4.0. Audio: copyright of the rights holders, for research use.

.PARAMETER DataDir
    Where to put the data. Default: .bench-data in the repository root.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\fetch_giantsteps.ps1
#>
param(
    [string]$DataDir = (Join-Path (Split-Path -Parent $PSScriptRoot) ".bench-data")
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest is very slow with the progress bar on
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Mirror = "https://www.cp.jku.at/datasets/giantsteps/backup/"
$Datasets = @(
    @{ Name = "key";   Repo = "https://github.com/GiantSteps/giantsteps-key-dataset.git" },
    @{ Name = "tempo"; Repo = "https://github.com/GiantSteps/giantsteps-tempo-dataset.git" }
)

if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
    Write-Error "git is required to fetch the annotations."
    exit 1
}
New-Item -ItemType Directory -Force -Path $DataDir | Out-Null

$totalFailed = 0
foreach ($ds in $Datasets) {
    $dir = Join-Path $DataDir $ds.Name
    if (-not (Test-Path (Join-Path $dir "md5"))) {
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
    $md5Files = Get-ChildItem -Path (Join-Path $dir "md5") -Filter "*.md5"
    foreach ($md5File in $md5Files) {
        $id = [IO.Path]::GetFileNameWithoutExtension($md5File.Name)   # e.g. 1004923.LOFI
        $want = ((Get-Content -Raw $md5File.FullName).Trim().Split(" ")[0]).ToLower()
        $out = Join-Path $audioDir "$id.mp3"

        if ((Test-Path $out) -and ((Get-FileHash -Algorithm MD5 $out).Hash.ToLower() -eq $want)) {
            $present++
            continue
        }

        $ok = $false
        foreach ($attempt in 1..3) {
            try {
                Invoke-WebRequest -UseBasicParsing -UserAgent "stratum-dsp-benchmark" -Uri "$Mirror$id.mp3" -OutFile $out
                if ((Get-FileHash -Algorithm MD5 $out).Hash.ToLower() -eq $want) {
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
            Write-Warning "failed: $($ds.Name) $id"
            if (Test-Path $out) { Remove-Item $out -Force }
        }
    }

    Write-Host "$($ds.Name): downloaded=$downloaded already_present=$present failed=$failed (of $($md5Files.Count))"
    $totalFailed += $failed
}

if ($totalFailed -gt 0) {
    Write-Error "$totalFailed file(s) failed. Re-run the script to retry."
    exit 1
}
Write-Host "GiantSteps data ready in $DataDir"
