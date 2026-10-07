<#
.SYNOPSIS
  Fetch the DS test ROMs and ARM SingleStepTests into tools/tests (gitignored).

  - Atem2069/armwrestler-fixed -> $PEAR_TESTS_DIR/armwrestler    (ARM9 instruction tester: mic-'s
                                                                  armwrestler with the hardware fixes
                                                                  (TCM init, IME write) and its font;
                                                                  ships armwrestler.nds)
  - RockPolish/rockwrestler    -> $PEAR_TESTS_DIR/rockwrestler   (IPC, memory control, ARMv5; ships a .nds)
  - SingleStepTests/ARM7TDMI   -> $PEAR_TESTS_DIR/ARM7TDMI       (ARMv4T single-step JSON, ~1 GB;
                                                                  only with -SingleStep)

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

function Clone-OrPull($url, $dest) {
    if (Test-Path (Join-Path $dest '.git')) {
        Write-Host "updating $dest"
        git -C $dest pull -q --ff-only
    } else {
        Write-Host "cloning $url -> $dest"
        git clone -q --depth 1 $url $dest
    }
}

Clone-OrPull 'https://github.com/Atem2069/armwrestler-fixed.git' (Join-Path $TestsDir 'armwrestler')
Clone-OrPull 'https://github.com/RockPolish/rockwrestler.git'   (Join-Path $TestsDir 'rockwrestler')
if ($SingleStep) {
    Clone-OrPull 'https://github.com/SingleStepTests/ARM7TDMI.git' (Join-Path $TestsDir 'ARM7TDMI')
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
