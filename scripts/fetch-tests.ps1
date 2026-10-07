<#
.SYNOPSIS
  Fetch the DS test ROMs and ARM SingleStepTests into tools/tests (gitignored).

  - Atem2069/armwrestler-fixed -> $PEAR_TESTS_DIR/armwrestler    (ARM9 instruction tester: mic-'s
                                                                  armwrestler with the hardware fixes
                                                                  (TCM init, IME write) and its font;
                                                                  ships armwrestler.nds)
  - RockPolish/rockwrestler    -> $PEAR_TESTS_DIR/rockwrestler   (IPC, memory control, ARMv5; ships a .nds)
  - SingleStepTests/ARM7TDMI   -> $PEAR_TESTS_DIR/ARM7TDMI       (ARMv4T single-step tests, ~1.9 GB;
                                                                  only with -SingleStep; CI uses
                                                                  scripts/fetch-sst-head.sh)

  Then builds Pear's own test ROMs (tests/roms/*, MIT) in the pinned BlocksDS image through Docker,
  unless -NoBuild or there are none yet.

.PARAMETER TestsDir
  Defaults to $env:PEAR_TESTS_DIR, else <repo>/tools/tests.
#>
[CmdletBinding()]
param(
    [string]$TestsDir = $(if ($env:PEAR_TESTS_DIR) { $env:PEAR_TESTS_DIR } else { Join-Path $PSScriptRoot '..\tools\tests' }),
    [switch]$SingleStep,
    [switch]$NoBuild
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $TestsDir | Out-Null
$TestsDir = (Resolve-Path $TestsDir).Path

# Each source at a pinned commit (same pins as .github/workflows/ci.yml).
function Fetch-Pinned($url, $sha, $dest) {
    if (-not (Test-Path (Join-Path $dest '.git'))) {
        Write-Host "cloning $url -> $dest"
        git init -q $dest
        git -C $dest remote add origin $url
    }
    if ((git -C $dest rev-parse -q --verify HEAD 2>$null) -ne $sha) {
        Write-Host "fetching $url @ $sha"
        git -C $dest fetch -q --depth 1 origin $sha
        git -C $dest checkout -q --detach FETCH_HEAD
    }
}

# Atem2069/armwrestler-fixed, 2024-07-28 ("Update README.md")
Fetch-Pinned 'https://github.com/Atem2069/armwrestler-fixed.git' 'de92073daac1838c0f01339f285e312b4865a4c6' (Join-Path $TestsDir 'armwrestler')
# RockPolish/rockwrestler, 2023-04-02 ("Update rockwrestler.nds")
Fetch-Pinned 'https://github.com/RockPolish/rockwrestler.git' 'b0067a06cddb9bbc9c46ecf0c60a2d572594e581' (Join-Path $TestsDir 'rockwrestler')
if ($SingleStep) {
    # SingleStepTests/ARM7TDMI at scripts/sst-pin.txt (~1.9 GB; CI fetches file heads instead)
    $sst = (Get-Content (Join-Path $PSScriptRoot 'sst-pin.txt') -TotalCount 1).Trim()
    Fetch-Pinned 'https://github.com/SingleStepTests/ARM7TDMI.git' $sst (Join-Path $TestsDir 'ARM7TDMI')
}

$own = Get-ChildItem (Join-Path $PSScriptRoot '..\tests\roms\*\Makefile') -ErrorAction SilentlyContinue
if (-not $NoBuild -and $own) {
    $repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
    $image = Get-Content (Join-Path $PSScriptRoot 'blocksds-image.txt') -TotalCount 1
    Write-Host "building test ROMs in $image"
    docker run --rm -v "${repo}:/pear" -v "${TestsDir}:/tests" $image sh /pear/scripts/build-test-roms.sh /tests
    if ($LASTEXITCODE -ne 0) { throw "build-test-roms.sh failed ($LASTEXITCODE)" }
}

Write-Host ""
Write-Host "done. set:  `$env:PEAR_TESTS_DIR = `"$TestsDir`""
