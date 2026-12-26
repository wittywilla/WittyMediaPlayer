# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors

<#
.SYNOPSIS
  Makes the Windows installer (.msi) from the folder scripts/build-windows.sh built.
.DESCRIPTION
  Needs the WiX Toolset, on the PATH or at $env:WIX_EXE, with its two extensions:
    dotnet tool install --tool-path <folder> wix --version 6.0.2
    wix extension add -g WixToolset.UI.wixext/6.0.2 WixToolset.Util.wixext/6.0.2
.EXAMPLE
  packaging\windows\build-msi.ps1 -Version 0.1.1 -PackageDir .build\WittyMediaPlayer-0.1.1-windows-amd64 -OutDir .build
#>
param(
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$PackageDir,
  [string]$OutDir = ".build",
  # The processor the folder was built for. Left out, the folder's name says.
  [ValidateSet("", "x64", "arm64")][string]$Arch = ""
)
$ErrorActionPreference = "Stop"
$here = $PSScriptRoot
$root = (Resolve-Path (Join-Path $here "..\..")).Path
$wix = if ($env:WIX_EXE) { $env:WIX_EXE } elseif (Get-Command wix -ErrorAction SilentlyContinue) { "wix" } else { throw "The WiX Toolset is not installed: see the top of this script." }
$PackageDir = (Resolve-Path $PackageDir).Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path

if (-not $Arch) { $Arch = if ($PackageDir -match '-windows-arm64\\?$') { "arm64" } else { "x64" } }
# The name release files use, and the one people are told.
$label = @{ x64 = "amd64"; arm64 = "arm64" }[$Arch]
$processorName = @{ x64 = "64-bit Intel and AMD processors"; arm64 = "Arm processors" }[$Arch]

# The programs must be for that processor: a package is never labelled as something it isn't.
$machine = @{ x64 = 0x8664; arm64 = 0xAA64 }[$Arch]
foreach ($exe in Get-ChildItem -LiteralPath $PackageDir -Recurse -File -Filter *.exe) {
  $bytes = [IO.File]::ReadAllBytes($exe.FullName)
  $found = [BitConverter]::ToUInt16($bytes, [BitConverter]::ToInt32($bytes, 0x3C) + 4)
  if ($found -ne $machine) { throw "$($exe.Name) isn't built for $Arch" }
}

# Windows Installer versions are three numbers; what's after them is for people to read.
$numeric = ($Version -replace '^(\d+\.\d+\.\d+).*$', '$1')
if ($numeric -notmatch '^\d+\.\d+\.\d+$') { throw "$Version doesn't start with three numbers" }

foreach ($need in "wittymediaplayer.exe", "Uninstall WittyMediaPlayer.exe", "package-files.txt", "bin\wittymediaplayer-updater.exe", "bin\wmp-disc-helper.exe", "bin\witty-cd-drive.exe", "avcodec-63.dll", "java\bin\java.exe") {
  if (-not (Test-Path -LiteralPath (Join-Path $PackageDir $need))) { throw "$need isn't in $PackageDir" }
}

$work = Join-Path $OutDir (".msi-work-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Force $work | Out-Null
try {
  # The icon and the wizard's pictures, drawn by WittyMediaServer's witty-icons (scripts/sync-brand.sh).
  Copy-Item (Join-Path $root "resources\WittyMediaPlayer.ico") $work
  Copy-Item (Join-Path $root "resources\windows\banner.bmp") $work
  Copy-Item (Join-Path $root "resources\windows\welcome.bmp") $work

  # What Installed apps says it takes up.
  $sizeKB = [int64](((Get-ChildItem -LiteralPath $PackageDir -Recurse -File | Measure-Object Length -Sum).Sum) / 1024)
  $out = Join-Path $OutDir "WittyMediaPlayer-$Version-windows-$label.msi"
  & $wix build `
    (Join-Path $here "WittyMediaPlayer.wxs") (Join-Path $here "WittyUI.wxs") `
    -arch $Arch `
    -d "ProcessorName=$processorName" `
    -d "Version=$numeric" -d "DisplayVersion=$Version" -d "SizeKB=$sizeKB" `
    -bindpath "pkg=$PackageDir" -bindpath "res=$work" `
    -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext `
    -intermediatefolder (Join-Path $work "intermediate") `
    -o $out
  if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
  # What the installer says about itself (its files are compressed: build-windows.sh searched them).
  $py = Get-Command python, python3 -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
  if (-not $py) { Remove-Item -Force $out; throw "Python is missing: the installer can't be checked for this computer's paths" }
  & $py.Source -I (Join-Path $root "scripts\check-build-paths.py") --folder $PackageDir $out
  if ($LASTEXITCODE -ne 0) { Remove-Item -Force $out; throw "the installer names this computer's folders or account" }
  Remove-Item -Force -ErrorAction SilentlyContinue ($out -replace '\.msi$', '.wixpdb')
  Write-Host "   -> $out"
} finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $work
}
