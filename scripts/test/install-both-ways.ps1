# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 WittyWilla and contributors
# Installs the MSI for just this account and then for everyone, with some of its options, looks at what a person would
# find (the program, the shortcuts, the Open with entries, Installed apps), removes it with its own uninstaller and
# looks that nothing is left. It changes the computer it runs on, so it runs on GitHub's throwaway machines only.
#
#   pwsh scripts/test/install-both-ways.ps1 -Msi <file>
param([Parameter(Mandatory)][string]$Msi)
$ErrorActionPreference = "Stop"
if ($env:GITHUB_ACTIONS -ne "true") { throw "This installs and removes the player for every account: only for GitHub's machines." }
$Msi = (Resolve-Path -LiteralPath $Msi).Path
$script:bad = 0
function Check([bool]$ok, [string]$what) {
  if ($ok) { Write-Host "ok: $what" } else { Write-Host "FAIL: $what"; $script:bad++ }
}

$ways = @(
  @{ Name = "just this account"; Property = 'MSIINSTALLPERUSER=1'; Hive = "HKCU:"; Desktop = "DesktopDirectory"; Menu = "Programs"; Other = "HKLM:" },
  @{ Name = "everyone"; Property = 'MSIINSTALLPERUSER=""'; Hive = "HKLM:"; Desktop = "CommonDesktopDirectory"; Menu = "CommonPrograms"; Other = "HKCU:" }
)
foreach ($way in $ways) {
  $n = $way.Name
  Write-Host "== for $n"
  $log = Join-Path $env:RUNNER_TEMP "msi-both-ways.log"
  # A desktop shortcut is asked for; video and disc images are on by default; music is turned off.
  $p = Start-Process msiexec.exe -ArgumentList @("/i", "`"$Msi`"", "/qn", $way.Property, "DESKTOPSHORTCUT=1", "ASSOCMUSIC=0", "/l*v", "`"$log`"") -Wait -PassThru
  if ($p.ExitCode -ne 0) { Get-Content $log -Tail 60; throw "msiexec exited $($p.ExitCode) for $n" }

  $entry = "$($way.Hive)\Software\Microsoft\Windows\CurrentVersion\Uninstall\WittyMediaPlayer"
  Check (Test-Path $entry) "$($n): it is in Installed apps"
  Check (-not (Test-Path $entry.Replace($way.Hive, $way.Other))) "$($n): and only there"
  $dir = (Get-ItemProperty $entry).InstallLocation
  $exe = Join-Path $dir "wittymediaplayer.exe"
  Check (Test-Path -LiteralPath $exe) "$($n): the program is in $dir"
  $everyones = $dir.StartsWith($env:ProgramFiles, [StringComparison]::OrdinalIgnoreCase)
  Check ($everyones -eq ($n -eq "everyone")) "$($n): in the right place for it"

  $links = @("Desktop", "Menu") | ForEach-Object { Join-Path ([Environment]::GetFolderPath($way[$_])) "WittyMediaPlayer.lnk" }
  foreach ($l in $links) {
    Check (Test-Path -LiteralPath $l) "$($n): shortcut $l"
    if (Test-Path -LiteralPath $l) {
      $target = (New-Object -ComObject WScript.Shell).CreateShortcut($l).TargetPath
      Check ($target -eq $exe) "$($n): which starts the program"
    }
  }

  $classes = "$($way.Hive)\Software\Classes"
  foreach ($kind in @{ Video = $true; Disc = $true; Music = $false }.GetEnumerator()) {
    $key = "$classes\WittyMediaPlayer.$($kind.Key)\shell\open\command"
    Check ((Test-Path $key) -eq $kind.Value) "$($n): Open with for $($kind.Key) is $(if ($kind.Value) { 'there' } else { 'not there, as asked' })"
  }
  $list = Get-Item "$classes\.mkv\OpenWithProgids" -ErrorAction SilentlyContinue
  Check ($null -ne $list -and $list.Property -contains "WittyMediaPlayer.Video") "$($n): a video file lists the player under Open with"

  $p = Start-Process -FilePath (Join-Path $dir "Uninstall WittyMediaPlayer.exe") -ArgumentList "/S" -Wait -PassThru
  # The uninstaller hands over to a copy of itself, to remove its own file.
  $end = (Get-Date).AddSeconds(90)
  while ((Get-Date) -lt $end -and ((Test-Path $entry) -or (Test-Path -LiteralPath $dir))) { Start-Sleep -Milliseconds 500 }
  Check (-not (Test-Path $entry)) "$($n): gone from Installed apps"
  Check (-not (Test-Path -LiteralPath $dir)) "$($n): its folder is gone"
  foreach ($l in $links) { Check (-not (Test-Path -LiteralPath $l)) "$($n): gone: $l" }
  foreach ($kind in "Video", "Disc") { Check (-not (Test-Path "$classes\WittyMediaPlayer.$kind")) "$($n): Open with for $kind is gone" }
}
if ($script:bad) { Write-Host "FAILED: $script:bad"; exit 1 }
Write-Host "Installed and removed both ways."
