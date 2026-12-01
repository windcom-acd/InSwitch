#requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$DebugBuild,
    [switch]$Run
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

function Find-WinLibsBin {
    $packages = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages'
    if (Test-Path $packages) {
        $bins = Get-ChildItem -Path $packages -Directory -Filter 'BrechtSanders.WinLibs*' -ErrorAction SilentlyContinue |
            ForEach-Object { Join-Path $_.FullName 'mingw64\bin' }
        foreach ($bin in $bins) {
            if (Test-Path (Join-Path $bin 'x86_64-w64-mingw32-gcc.exe')) {
                return $bin
            }
        }
        # Some WinLibs packages unpack the bin directory directly.
        $bins = Get-ChildItem -Path $packages -Directory -Filter 'BrechtSanders.WinLibs*' -ErrorAction SilentlyContinue |
            ForEach-Object { Join-Path $_.FullName 'bin' }
        foreach ($bin in $bins) {
            if (Test-Path (Join-Path $bin 'x86_64-w64-mingw32-gcc.exe')) {
                return $bin
            }
        }
    }
    return $null
}

$bin = Find-WinLibsBin
if (-not $bin) {
    Write-Host 'WinLibs GCC was not found.' -ForegroundColor Red
    Write-Host 'Install it with:'
    Write-Host '  winget install BrechtSanders.WinLibs.POSIX.UCRT'
    Write-Host 'then run this script again.'
    exit 1
}

$env:Path = "$bin;$env:USERPROFILE\.cargo\bin;$env:Path"
Write-Host "Using MinGW: $bin"

$installed = & rustup target list --installed 2>$null
if ($installed -notcontains 'x86_64-pc-windows-gnu') {
    Write-Host 'Adding the x86_64-pc-windows-gnu Rust target...'
    & rustup target add x86_64-pc-windows-gnu
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$cargoArgs = @('build', '--target', 'x86_64-pc-windows-gnu')
if (-not $DebugBuild) {
    $cargoArgs += '--release'
}

Write-Host "Running: cargo $($cargoArgs -join ' ')"
& cargo @cargoArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$profile = if ($DebugBuild) { 'debug' } else { 'release' }
$exe = Join-Path $root "target\x86_64-pc-windows-gnu\$profile\inswitch.exe"
Write-Host ''
Write-Host "Built: $exe" -ForegroundColor Green

if ($Run) {
    Start-Process -FilePath $exe
}
