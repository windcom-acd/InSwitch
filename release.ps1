#requires -Version 5.1
<#
.SYNOPSIS
  Builds InSwitch and its installer, and optionally publishes a GitHub release.

.DESCRIPTION
  1. Set the new version in Cargo.toml (version = "x.y.z").
  2. Run .\release.ps1 to build dist\inswitch.exe and dist\InSwitch-Setup.exe.
  3. Run .\release.ps1 -Publish to also create the GitHub release vX.Y.Z with
     the installer attached. Installed copies of InSwitch find it through
     "Check for updates".

  Publishing uses the GitHub CLI (gh) and its signed-in account, which must be
  allowed to create releases in the repository below. The repository must be
  public, so InSwitch can download releases without signing in.

.EXAMPLE
  .\release.ps1 -Publish -Notes "Faster file copy, fixed tray menu"
#>
[CmdletBinding()]
param(
    [switch]$Publish,
    [string]$Notes = '',
    [string]$Repo = 'windcom-acd/InSwitch'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'No version found in Cargo.toml' }
$tag = "v$version"
Write-Host "InSwitch $version" -ForegroundColor Cyan

# MinGW (same as build.ps1)
$packages = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages'
$bin = Get-ChildItem -Path $packages -Directory -Filter 'BrechtSanders.WinLibs*' -ErrorAction SilentlyContinue |
    ForEach-Object { Join-Path $_.FullName 'mingw64\bin' } |
    Where-Object { Test-Path (Join-Path $_ 'x86_64-w64-mingw32-gcc.exe') } |
    Select-Object -First 1
if (-not $bin) { throw 'WinLibs GCC was not found. Install it with: winget install BrechtSanders.WinLibs.POSIX.UCRT' }
$env:Path = "$bin;$env:USERPROFILE\.cargo\bin;$env:Path"

$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup was not found. Install it with: winget install JRSoftware.InnoSetup' }

if ($Publish) {
    & gh release view $tag --repo $Repo *> $null
    if ($LASTEXITCODE -eq 0) { throw "Release $tag already exists in $Repo. Raise the version in Cargo.toml first." }
}

Write-Host 'Running tests...'
& cargo test --target x86_64-pc-windows-gnu --quiet
if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }

Write-Host 'Building the release exe...'
# A separate target folder, so a running copy of InSwitch does not block the build.
& cargo build --release --target x86_64-pc-windows-gnu --target-dir target\next
if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
$exe = Join-Path $root 'target\next\x86_64-pc-windows-gnu\release\inswitch.exe'

New-Item -ItemType Directory -Force dist | Out-Null
$distExe = Join-Path $root 'dist\inswitch.exe'
try {
    Copy-Item $exe $distExe -Force
} catch {
    # The previous build is running: Windows allows renaming it.
    Remove-Item "$distExe.old" -ErrorAction SilentlyContinue
    Rename-Item $distExe 'inswitch.exe.old'
    Copy-Item $exe $distExe
}

Write-Host 'Building the installer...'
& $iscc /Q "/DAppVersion=$version" installer\InSwitch.iss
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
$setup = Join-Path $root 'dist\InSwitch-Setup.exe'
# Portable copy for running without installing.
$portable = Join-Path $root 'dist\InSwitch-Portable.exe'
Copy-Item $exe $portable -Force
Write-Host "Built: $distExe" -ForegroundColor Green
Write-Host "Built: $setup" -ForegroundColor Green
Write-Host "Built: $portable" -ForegroundColor Green

if ($Publish) {
    Write-Host "Publishing $tag to $Repo..."
    $ghArgs = @('release', 'create', $tag, $setup, $portable, '--repo', $Repo, '--title', "InSwitch $version")
    if ($Notes) { $ghArgs += @('--notes', $Notes) } else { $ghArgs += '--generate-notes' }
    & gh @ghArgs
    if ($LASTEXITCODE -ne 0) { throw 'Publishing failed' }
    Write-Host "Published: https://github.com/$Repo/releases/tag/$tag" -ForegroundColor Green
}
