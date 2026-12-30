<#
.SYNOPSIS
  Provisions gladius's OWN pinned Chrome-for-Testing engines (win64):
  chrome-headless-shell (default, "shell") and full Chromium ("chromium").

.DESCRIPTION
  Resolves PINNED Chrome-for-Testing builds (explicit version strings, never
  channel names). -Engine selects shell (default), chromium (aliases chrome
  and full), or all. Each engine has its own pinned asset URL, zip sha256 +
  size, cache dir <version>-<zip-sha8>, root dir and exe. scripts/chromium-manifest.json
  records both engines; its sha256 values were computed BY US from the real
  downloaded files (CfT JSON endpoints carry no sha256 field) and are the
  integrity root. Every zip AND every extracted file is verified against the
  manifest (exact set, no extras, every sha256 + size). Extraction is staged
  beside the cache dir and placed with an atomic rename.

  Owned paths ONLY: the cache root below plus the system temp dir. This
  script never reads, writes, or launches an ambient or shared browser and
  never touches the user's installed Brave/Edge/Chrome profiles.

  Recovery: delete the cache dir shown below (or re-run with -Force) and run
  this script again.

  -Check resolves the newest Stable CfT build from last-known-good-versions.json,
  prints BOTH pinned versions plus the latest Stable and whether an update is
  available, and downloads nothing. -Update resolves the newest Stable (or an
  explicit -Version override) for the selected engine(s), downloads/verifies
  the selected zip(s), computes the complete per-engine record(s) from the
  real extracted files, places + re-verifies the new cache dir(s), and ONLY
  THEN atomically rewrites scripts/chromium-manifest.json, the pin constants
  in this script, and the runtime pin constants in src/browser.rs. It is a
  no-op (no download, no rewrite) for an engine whose pin already equals the
  target. -SourcePath supplies a local zip for one selected engine; it is
  rejected with -Engine all.
#>
param(
  [string]$Engine = 'shell',
  [string]$SourcePath = '',
  [switch]$Force,
  [switch]$Check,
  [switch]$Update,
  [string]$Version = ''
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# Shell pin constants (keep in lockstep with scripts/chromium-manifest.json).
$PinnedVersion = '156.0.8078.80'
$Platform = 'win64'
$ShellAssetName = 'chrome-headless-shell-win64.zip'
$AssetUrl = 'https://storage.googleapis.com/chrome-for-testing-public/156.0.8078.80/win64/chrome-headless-shell-win64.zip'
$ExpectedZipSha256 = '10a77466005e7f64e00f1a75fd1ea81f4a38a60093c65fea6895843b26e60a9a'
$ExpectedZipSize = 125772546
$ShellRoot = 'chrome-headless-shell-win64'
$ShellExe = 'chrome-headless-shell.exe'

# Full Chromium pin constants (keep in lockstep with scripts/chromium-manifest.json).
$FullPinnedVersion = '156.0.8078.80'
$FullAssetName = 'chrome-win64.zip'
$FullAssetUrl = 'https://storage.googleapis.com/chrome-for-testing-public/156.0.8078.80/win64/chrome-win64.zip'
$FullExpectedZipSha256 = '16edb57d6107bf1c48a7c149b8d78b155fe614410093796dd72441fd6640540f'
$FullExpectedZipSize = 208152768
$FullRoot = 'chrome-win64'
$FullExe = 'chrome.exe'

$ManifestName = 'chromium-manifest.json'
$CacheOverrideEnv = 'GLADIUS_CHROMIUM_CACHE'
$GoodVersionsUrl = 'https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions.json'

function Write-Fail([string]$Message) {
  Write-Host $Message
  exit 1
}

function Get-EngineTable {
  return [ordered]@{
    shell = [ordered]@{
      Key = 'shell'
      ManifestKey = 'browser'
      Label = 'chrome-headless-shell (shell)'
      PinnedVersion = $PinnedVersion
      AssetName = $ShellAssetName
      AssetUrl = $AssetUrl
      ExpectedZipSha256 = $ExpectedZipSha256.ToLowerInvariant()
      ExpectedZipSize = [long]$ExpectedZipSize
      Root = $ShellRoot
      Exe = $ShellExe
      ExeRel = ($ShellRoot + '/' + $ShellExe)
    }
    chromium = [ordered]@{
      Key = 'chromium'
      ManifestKey = 'fullChromium'
      Label = 'full Chromium (chromium)'
      PinnedVersion = $FullPinnedVersion
      AssetName = $FullAssetName
      AssetUrl = $FullAssetUrl
      ExpectedZipSha256 = $FullExpectedZipSha256.ToLowerInvariant()
      ExpectedZipSize = [long]$FullExpectedZipSize
      Root = $FullRoot
      Exe = $FullExe
      ExeRel = ($FullRoot + '/' + $FullExe)
    }
  }
}

function Resolve-EngineSelection([string]$Raw) {
  $v = $Raw.Trim().ToLowerInvariant()
  switch ($v) {
    'shell' { return @('shell') }
    'chromium' { return @('chromium') }
    'chrome' { return @('chromium') }
    'full' { return @('chromium') }
    'all' { return @('shell', 'chromium') }
    default {
      Write-Host ("scripts\fetch-chromium.ps1: unknown -Engine '{0}' (use shell, chromium, chrome, full, or all); wrote nothing." -f $Raw)
      exit 1
    }
  }
}

function Assert-CfTVersion([string]$Ver) {
  if ([string]::IsNullOrWhiteSpace($Ver) -or $Ver -notmatch '^[0-9]+(\.[0-9]+)+$') {
    Write-Host ("scripts\fetch-chromium.ps1: invalid CfT version '{0}'; wrote nothing." -f $Ver)
    exit 1
  }
}

function Get-StableCfTVersion {
  try {
    $g = Invoke-RestMethod -Uri $GoodVersionsUrl
  } catch {
    Write-Host ('scripts\fetch-chromium.ps1: failed to resolve Stable CfT version from {0}: {1}; wrote nothing.' -f $GoodVersionsUrl, $_.Exception.Message)
    exit 1
  }
  $v = $g.channels.Stable.version
  if ([string]::IsNullOrWhiteSpace($v)) {
    Write-Host ('scripts\fetch-chromium.ps1: Stable channel version missing in {0}; wrote nothing.' -f $GoodVersionsUrl)
    exit 1
  }
  return $v
}

function Get-CfTAssetUrl([string]$AssetName, [string]$Ver) {
  Assert-CfTVersion $Ver
  return ('https://storage.googleapis.com/chrome-for-testing-public/{0}/win64/{1}' -f $Ver, $AssetName)
}

function Get-CacheRoot {
  $CacheOverrideItem = Get-Item -LiteralPath ("env:" + $CacheOverrideEnv) -ErrorAction SilentlyContinue
  $CacheRoot = if ($null -ne $CacheOverrideItem) { $CacheOverrideItem.Value } else { '' }
  if ([string]::IsNullOrWhiteSpace($CacheRoot)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
      Write-Fail ('scripts\fetch-chromium.ps1: LOCALAPPDATA is unset and {0} is unset; set one of them; wrote nothing.' -f $CacheOverrideEnv)
    }
    $CacheRoot = Join-Path $env:LOCALAPPDATA 'gladius\chromium'
  }
  return $CacheRoot
}

function Get-RelFiles([string]$Dir) {
  $out = @()
  foreach ($f in Get-ChildItem -LiteralPath $Dir -Recurse -File) {
    $rel = $f.FullName.Substring($Dir.Length + 1).Replace('\', '/')
    # The Node launcher writes its .ready marker beside the extracted root;
    # it is owned metadata, not part of the upstream zip file set.
    if ($rel -eq '.ready') { continue }
    $out += [pscustomobject]@{ Rel = $rel; Full = $f.FullName; Size = $f.Length }
  }
  return $out
}

function Get-ManifestRecord($Manifest, [string]$Key) {
  $p = $Manifest.PSObject.Properties[$Key]
  if ($null -eq $p) { return $null }
  return $p.Value
}

function Test-ManifestRecordDrift($Eng, $Record) {
  $mk = $Eng.ManifestKey
  if ($null -eq $Record) {
    Write-Host ("scripts\fetch-chromium.ps1: manifest drift: missing record '{0}' in {1}; wrote nothing." -f $mk, $ManifestName)
    return $true
  }
  if ($Record.version -ne $Eng.PinnedVersion -or $Record.asset.url -ne $Eng.AssetUrl -or
      $Record.asset.name -ne $Eng.AssetName -or
      $Record.asset.sha256.ToLowerInvariant() -ne $Eng.ExpectedZipSha256.ToLowerInvariant() -or
      [long]$Record.asset.size -ne [long]$Eng.ExpectedZipSize -or
      $Record.root -ne $Eng.Root -or $Record.exe -ne $Eng.Exe) {
    Write-Host ("scripts\fetch-chromium.ps1: manifest drift ({0}): version/asset.url/name/sha256/size/root/exe do not match the pin constants at the top of this script; update both in lockstep; wrote nothing." -f $mk)
    return $true
  }
  if ($null -eq $Record.files -or $Record.files.Count -ne [long]$Record.fileCount) {
    Write-Host ("scripts\fetch-chromium.ps1: manifest drift ({0}): file list count does not match fileCount; wrote nothing." -f $mk)
    return $true
  }
  $exeRel = $Eng.ExeRel
  $exeEntry = $Record.files | Where-Object { $_.name -eq $exeRel } | Select-Object -First 1
  if ($null -eq $exeEntry) {
    Write-Host ("scripts\fetch-chromium.ps1: manifest drift ({0}): files list has no entry for {1}; wrote nothing." -f $mk, $exeRel)
    return $true
  }
  return $false
}

function Test-RecordAgainstDir {
  param([string]$Dir, $Record, [string]$ExeRel, [bool]$Verbose)
  $exePath = Join-Path $Dir $ExeRel.Replace('/', '\')
  if (-not (Test-Path -LiteralPath $exePath -PathType Leaf)) {
    if ($Verbose) { Write-Host ('check {0}: exe missing: {1}' -f $ExeRel, $exePath) }
    return $false
  }
  $want = @{}
  foreach ($e in $Record.files) { $want[$e.name] = $e }
  $actual = @(Get-RelFiles $Dir)
  if ($actual.Count -ne $want.Count) {
    if ($Verbose) { Write-Host ('check file set: found={0} expected={1}; mismatch.' -f $actual.Count, $want.Count) }
    return $false
  }
  $bad = 0
  $bytes = [long]0
  foreach ($a in $actual) {
    $e = $want[$a.Rel]
    if ($null -eq $e) {
      if ($Verbose) { Write-Host ('check extra file not in manifest: {0}' -f $a.Rel) }
      $bad++
      continue
    }
    $bytes += [long]$a.Size
    if ([long]$a.Size -ne [long]$e.size) {
      if ($Verbose) { Write-Host ('check {0}: size mismatch computed={1} expected={2}' -f $a.Rel, $a.Size, $e.size) }
      $bad++
      continue
    }
    $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $a.Full).Hash.ToLowerInvariant()
    if ($h -ne $e.sha256.ToLowerInvariant()) {
      if ($Verbose) { Write-Host ('check {0}: sha256 mismatch computed={1} expected={2}' -f $a.Rel, $h, $e.sha256) }
      $bad++
    }
  }
  if ([long]$Record.totalSize -gt 0 -and $bytes -ne [long]$Record.totalSize) {
    if ($Verbose) { Write-Host ('check tree: bytes={0} expected totalSize={1}' -f $bytes, $Record.totalSize) }
    return $false
  }
  $exeEntry = $want[$ExeRel]
  if ($null -eq $exeEntry) {
    if ($Verbose) { Write-Host ('check {0}: no manifest entry' -f $ExeRel) }
    return $false
  }
  $exeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exePath).Hash.ToLowerInvariant()
  $exeLen = (Get-Item -LiteralPath $exePath).Length
  if ($Verbose) {
    Write-Host ('check {0}: computed={1} expected={2} size={3} expected-size={4}' -f $ExeRel, $exeHash, $exeEntry.sha256, $exeLen, $exeEntry.size)
    Write-Host ('check tree ({0}): files={1} bytes={2} mismatches={3}' -f $Record.version, $actual.Count, $bytes, $bad)
  }
  return ($bad -eq 0)
}

function Write-FilesAtomic($Items) {
  $temps = @()
  try {
    foreach ($it in $Items) {
      $dir = Split-Path -Parent $it.Path
      $tmp = Join-Path $dir ('.tmp-' + [System.IO.Path]::GetRandomFileName())
      [System.IO.File]::WriteAllText($tmp, $it.Text, [System.Text.UTF8Encoding]::new($false))
      $temps += [pscustomobject]@{ Tmp = $tmp; Path = $it.Path }
    }
    foreach ($t in $temps) {
      if (Test-Path -LiteralPath $t.Path) {
        $bak = $t.Path + '.bak-' + [System.IO.Path]::GetRandomFileName()
        [System.IO.File]::Replace($t.Tmp, $t.Path, $bak)
        if (Test-Path -LiteralPath $bak) { Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue }
      } else {
        [System.IO.File]::Move($t.Tmp, $t.Path)
      }
    }
  } finally {
    foreach ($t in $temps) {
      if (Test-Path -LiteralPath $t.Tmp) {
        Remove-Item -LiteralPath $t.Tmp -Force -ErrorAction SilentlyContinue
      }
    }
  }
}

$EngineTable = Get-EngineTable

if ($Check -and $Update) {
  Write-Host 'scripts\fetch-chromium.ps1: -Check and -Update are mutually exclusive; wrote nothing.'
  exit 1
}
if ($Version -ne '' -and -not $Check -and -not $Update) {
  Write-Host 'scripts\fetch-chromium.ps1: -Version requires -Check or -Update; wrote nothing.'
  exit 1
}

# Validate the selector even for -Check so a typo never looks like success.
$SelectedEngines = Resolve-EngineSelection $Engine
if ($SelectedEngines.Count -gt 1 -and -not [string]::IsNullOrWhiteSpace($SourcePath)) {
  Write-Host 'scripts\fetch-chromium.ps1: -SourcePath supplies one zip for one selected engine; it cannot be combined with -Engine all; wrote nothing.'
  exit 1
}

if ($Check) {
  if ($Version -ne '') { Assert-CfTVersion $Version }
  $target = if ($Version -ne '') { $Version } else { Get-StableCfTVersion }
  $src = if ($Version -ne '') { 'explicit -Version override' } else { $GoodVersionsUrl }
  Write-Host ('pinned version (shell): {0}' -f $EngineTable.shell.PinnedVersion)
  Write-Host ('pinned version (chromium): {0}' -f $EngineTable.chromium.PinnedVersion)
  Write-Host ('latest Stable version: {0} (resolved from {1})' -f $target, $src)
  foreach ($key in @('shell', 'chromium')) {
    $pv = $EngineTable[$key].PinnedVersion
    if ($target -eq $pv) {
      Write-Host ('update available ({0}): no (pinned is latest)' -f $key)
    } else {
      Write-Host ('update available ({0}): yes ({1} -> {2})' -f $key, $pv, $target)
    }
  }
  if (($target -ne $EngineTable.shell.PinnedVersion) -or ($target -ne $EngineTable.chromium.PinnedVersion)) {
    Write-Host 'run with -Update -Engine shell|chromium|all to download, verify, and recompute scripts/chromium-manifest.json.'
  }
  Write-Host 'check complete: downloaded nothing.'
  exit 0
}

$ManifestPath = Join-Path $PSScriptRoot $ManifestName
if (-not (Test-Path -LiteralPath $ManifestPath -PathType Leaf)) {
  Write-Fail ("scripts\fetch-chromium.ps1: manifest missing: {0}; wrote nothing." -f $ManifestPath)
}
$Manifest = Get-Content -LiteralPath $ManifestPath -Raw | ConvertFrom-Json

# Manifest and script pins must stay in lockstep for BOTH engines.
$ManifestRecords = @{}
foreach ($key in @('shell', 'chromium')) {
  $eng = $EngineTable[$key]
  $rec = Get-ManifestRecord $Manifest $eng.ManifestKey
  if (Test-ManifestRecordDrift $eng $rec) { exit 1 }
  $ManifestRecords[$key] = $rec
}

$CacheRoot = Get-CacheRoot

function Install-SelectedEngine {
  param($Eng, $Record, [string]$CacheRoot, [string]$SourcePath)
  $short8 = $Eng.ExpectedZipSha256.Substring(0, 8)
  $CacheDir = Join-Path $CacheRoot ("{0}-{1}" -f $Eng.PinnedVersion, $short8)
  $ExePath = Join-Path $CacheDir $Eng.ExeRel.Replace('/', '\')

  Write-Host ('engine: {0}' -f $Eng.Label)
  if (Test-RecordAgainstDir $CacheDir $Record $Eng.ExeRel $true) {
    Write-Host ('already present, verified: {0} matches the pin; nothing changed.' -f $ExePath)
    return
  }
  if ((Test-Path -LiteralPath $CacheDir) -and -not $Force) {
    Write-Host ('scripts\fetch-chromium.ps1: REFUSING: existing {0} cache at {1} failed verification (absent or hash/size mismatch); wrote nothing.' -f $Eng.Key, $CacheDir)
    Write-Host 'Delete that directory, or re-run with -Force to re-provision, then run scripts\fetch-chromium.ps1 again.'
    exit 1
  }
  if ($Force -and (Test-Path -LiteralPath $CacheDir)) {
    Write-Host ('-Force: removing existing cache at {0}' -f $CacheDir)
    Remove-Item -LiteralPath $CacheDir -Recurse -Force
  }

  $ZipPath = $SourcePath
  $DownloadedTemp = $false
  if ([string]::IsNullOrWhiteSpace($ZipPath)) {
    $ZipPath = Join-Path ([System.IO.Path]::GetTempPath()) ('gladius-{0}-{1}-{2}.zip' -f $Eng.Key, $Eng.PinnedVersion, [System.IO.Path]::GetRandomFileName())
    Write-Host ("downloading {0} -> {1}" -f $Eng.AssetUrl, $ZipPath)
    try {
      Invoke-WebRequest -Uri $Eng.AssetUrl -OutFile $ZipPath
    } catch {
      Write-Fail ('scripts\fetch-chromium.ps1: download failed ({0}): {1}; wrote nothing.' -f $Eng.Key, $_.Exception.Message)
    }
    $DownloadedTemp = $true
  } else {
    if (-not (Test-Path -LiteralPath $ZipPath -PathType Leaf)) {
      Write-Fail ("SourcePath not found: {0}" -f $ZipPath)
    }
    Write-Host ("using local zip: {0} (download skipped)" -f $ZipPath)
  }

  $stage = $null
  $placed = $false
  try {
    $zipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $ZipPath).Hash.ToLowerInvariant()
    $zipLen = (Get-Item -LiteralPath $ZipPath).Length
    $expZipLower = $Eng.ExpectedZipSha256.ToLowerInvariant()
    Write-Host ("check zip sha256 ({0}): computed={1} expected={2} size={3} expected-size={4}" -f $Eng.Key, $zipHash, $expZipLower, $zipLen, $Eng.ExpectedZipSize)
    if ($zipHash -ne $expZipLower) {
      Write-Fail ("zip sha256 mismatch ({0}): computed={1} expected={2}; wrote nothing." -f $Eng.Key, $zipHash, $expZipLower)
    }
    if ([long]$zipLen -ne [long]$Eng.ExpectedZipSize) {
      Write-Fail ("zip size mismatch ({0}): computed={1} expected={2}; wrote nothing." -f $Eng.Key, $zipLen, $Eng.ExpectedZipSize)
    }

    if (-not (Test-Path -LiteralPath $CacheRoot)) {
      New-Item -ItemType Directory -Path $CacheRoot | Out-Null
    }
    $stage = Join-Path $CacheRoot ('.stage-' + [System.IO.Path]::GetRandomFileName())
    New-Item -ItemType Directory -Path $stage | Out-Null
    Expand-Archive -LiteralPath $ZipPath -DestinationPath $stage -Force
    $stagedRoot = Join-Path $stage $Eng.Root
    if (-not (Test-Path -LiteralPath $stagedRoot -PathType Container)) {
      Write-Fail ('zip missing expected top dir ({0}): {1}; wrote nothing.' -f $Eng.Key, $Eng.Root)
    }
    $stagedExe = Join-Path $stagedRoot $Eng.Exe
    if (-not (Test-Path -LiteralPath $stagedExe -PathType Leaf)) {
      Write-Fail ('zip missing expected entry ({0}): {1}; wrote nothing.' -f $Eng.Key, $Eng.Exe)
    }

    $want = @{}
    foreach ($e in $Record.files) { $want[$e.name] = $e }
    $actual = @(Get-RelFiles $stage)
    if ($actual.Count -ne $want.Count) {
      Write-Fail ('staged file set mismatch ({0}): found={1} expected={2}; wrote nothing.' -f $Eng.Key, $actual.Count, $want.Count)
    }
    foreach ($a in $actual) {
      $e = $want[$a.Rel]
      if ($null -eq $e) {
        Write-Fail ('staged file not in manifest ({0}): {1}; wrote nothing.' -f $Eng.Key, $a.Rel)
      }
      if ([long]$a.Size -ne [long]$e.size) {
        Write-Fail ('staged {0}: size mismatch computed={1} expected={2}; wrote nothing.' -f $a.Rel, $a.Size, $e.size)
      }
      $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $a.Full).Hash.ToLowerInvariant()
      if ($h -ne $e.sha256.ToLowerInvariant()) {
        Write-Fail ('staged {0}: sha256 mismatch computed={1} expected={2}; wrote nothing.' -f $a.Rel, $h, $e.sha256)
      }
    }
    $exeEntry = $want[$Eng.ExeRel]
    $exeHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $stagedExe).Hash.ToLowerInvariant()
    $exeLen = (Get-Item -LiteralPath $stagedExe).Length
    Write-Host ('check staged {0}: computed={1} expected={2} size={3} expected-size={4}' -f $Eng.ExeRel, $exeHash, $exeEntry.sha256, $exeLen, $exeEntry.size)
    Write-Host ('check staged tree ({0}): files={1} all match manifest.' -f $Eng.Key, $actual.Count)

    Move-Item -LiteralPath $stage -Destination $CacheDir
    $placed = $true
    Write-Host ("placed {0}" -f $CacheDir)
  } finally {
    if (-not $placed -and $stage -and (Test-Path -LiteralPath $stage)) {
      Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($DownloadedTemp -and (Test-Path -LiteralPath $ZipPath)) {
      Remove-Item -LiteralPath $ZipPath -Force -ErrorAction SilentlyContinue
    }
  }

  if (-not (Test-RecordAgainstDir $CacheDir $Record $Eng.ExeRel $true)) {
    Write-Fail ('scripts\fetch-chromium.ps1: post-place verification FAILED ({0}); refusing.' -f $Eng.Key)
  }
  Write-Host ('chromium {0} provisioned and verified.' -f $Eng.Key)
  Write-Host ("binary: {0}" -f $ExePath)
}

if ($Update) {
  if ($Version -ne '') { Assert-CfTVersion $Version }
  $target = if ($Version -ne '') { $Version } else { Get-StableCfTVersion }
  $src = if ($Version -ne '') { 'explicit -Version override' } else { $GoodVersionsUrl }
  Write-Host ('pinned version (shell): {0}' -f $EngineTable.shell.PinnedVersion)
  Write-Host ('pinned version (chromium): {0}' -f $EngineTable.chromium.PinnedVersion)
  foreach ($key in $SelectedEngines) {
    Write-Host ('target version ({0}): {1} (resolved from {2})' -f $key, $target, $src)
  }

  $needsUpdate = @()
  foreach ($key in $SelectedEngines) {
    $eng = $EngineTable[$key]
    if ($target -eq $eng.PinnedVersion) {
      Write-Host ('{0} already pinned at {1}; no update; record untouched.' -f $key, $eng.PinnedVersion)
      continue
    }
    $needsUpdate += $key
  }
  if ($needsUpdate.Count -eq 0) {
    Write-Host ('already pinned at {0}; no update; manifest untouched.' -f $target)
    exit 0
  }

  $browserRsPath = Join-Path $PSScriptRoot '../src/browser.rs'
  if (-not (Test-Path -LiteralPath $browserRsPath -PathType Leaf)) {
    Write-Fail ("scripts\fetch-chromium.ps1: runtime pin file missing: {0}; wrote nothing." -f $browserRsPath)
  }
  $rsTextOriginal = [System.IO.File]::ReadAllText($browserRsPath)
  $fullVersionMatch = [regex]::Match($rsTextOriginal, '(?m)^\s*const\s+(\w*FULL\w*VERSION\w*)\s*:\s*&str\s*=\s*"([^"]*)";')
  $hasSeparateFullVersion = $fullVersionMatch.Success

  # The Rust runtime currently keeps ONE shell version constant shared by both
  # engines (separate full short8). Refuse a one-engine version bump that would
  # make the two manifest records disagree with that shared constant.
  if (-not $hasSeparateFullVersion) {
    $shellOld = $EngineTable.shell.PinnedVersion
    $fullOld = $EngineTable.chromium.PinnedVersion
    foreach ($key in $needsUpdate) {
      $otherOld = if ($key -eq 'shell') { $fullOld } else { $shellOld }
      if ($target -ne $otherOld) {
        Write-Fail ('scripts\fetch-chromium.ps1: src/browser.rs shares PINNED_CHROMIUM_VERSION for both engines and has no separate full-Chromium version constant; update both together with -Engine all (target {0} != other engine pin {1}); wrote nothing.' -f $target, $otherOld)
      }
    }
  }

  $stages = @()
  $tmpZips = @()
  $pending = [ordered]@{}
  try {
    foreach ($key in $needsUpdate) {
      $eng = $EngineTable[$key]
      $oldRec = $ManifestRecords[$key]
      $newVersion = $target
      $newAssetUrl = Get-CfTAssetUrl $eng.AssetName $newVersion
      Write-Host ('update available ({0}): yes ({1} -> {2})' -f $key, $oldRec.version, $newVersion)

      $zipPath = $SourcePath
      $downloadedTemp = $false
      if ([string]::IsNullOrWhiteSpace($zipPath)) {
        $zipPath = Join-Path ([System.IO.Path]::GetTempPath()) ('gladius-{0}-{1}-{2}.zip' -f $key, $newVersion, [System.IO.Path]::GetRandomFileName())
        Write-Host ("downloading {0}" -f $newAssetUrl)
        try {
          Invoke-WebRequest -Uri $newAssetUrl -OutFile $zipPath
        } catch {
          Write-Fail ('scripts\fetch-chromium.ps1: update download failed ({0}): {1}; wrote nothing.' -f $key, $_.Exception.Message)
        }
        $downloadedTemp = $true
        $tmpZips += $zipPath
      } else {
        if (-not (Test-Path -LiteralPath $zipPath -PathType Leaf)) {
          Write-Fail ("SourcePath not found: {0}" -f $zipPath)
        }
        Write-Host ("using local zip: {0} (download skipped)" -f $zipPath)
      }

      $zipHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash.ToLowerInvariant()
      $zipSize = [long](Get-Item -LiteralPath $zipPath).Length
      $newShort8 = $zipHash.Substring(0, 8)
      Write-Host ('update zip sha256 ({0}): {1} size={2}' -f $key, $zipHash, $zipSize)

      if (-not (Test-Path -LiteralPath $CacheRoot)) {
        New-Item -ItemType Directory -Path $CacheRoot | Out-Null
      }
      $stage = Join-Path $CacheRoot ('.stage-' + [System.IO.Path]::GetRandomFileName())
      New-Item -ItemType Directory -Path $stage | Out-Null
      $stages += $stage
      Expand-Archive -LiteralPath $zipPath -DestinationPath $stage -Force
      $updRoot = Join-Path $stage $eng.Root
      if (-not (Test-Path -LiteralPath $updRoot -PathType Container)) {
        Write-Fail ('update zip missing expected top dir ({0}): {1}; wrote nothing.' -f $key, $eng.Root)
      }
      $updExe = Join-Path $updRoot $eng.Exe
      if (-not (Test-Path -LiteralPath $updExe -PathType Leaf)) {
        Write-Fail ('update zip missing expected entry ({0}): {1}; wrote nothing.' -f $key, $eng.Exe)
      }
      $updFiles = @(Get-RelFiles $stage | Sort-Object Rel)
      if ($updFiles.Count -eq 0) {
        Write-Fail ('update zip contains no files ({0}); wrote nothing.' -f $key)
      }
      $fileEntries = @()
      $totalSize = [long]0
      foreach ($f in $updFiles) {
        $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $f.Full).Hash.ToLowerInvariant()
        $totalSize += [long]$f.Size
        $fileEntries += [ordered]@{ name = $f.Rel; sha256 = $h; size = [long]$f.Size }
      }
      $resolvedFrom = if ($Version -ne '') {
        ('explicit -Version {0} (CfT assetExists check {1}; a channel name is NOT a pin, the resolved version string is)' -f $newVersion, (Get-Date -Format 'yyyy-MM-dd'))
      } else {
        ('{0} (Stable channel pin, read {1}; a channel name is NOT a pin, the resolved version string is)' -f $GoodVersionsUrl, (Get-Date -Format 'yyyy-MM-dd'))
      }
      $newRecord = [ordered]@{
        project = $oldRec.project
        version = $newVersion
        platform = $Platform
        resolvedFrom = $resolvedFrom
        asset = [ordered]@{
          name = $eng.AssetName
          url = $newAssetUrl
          sha256 = $zipHash
          size = $zipSize
        }
        root = $eng.Root
        exe = $eng.Exe
        fileCount = [long]$fileEntries.Count
        totalSize = [long]$totalSize
        files = $fileEntries
      }
      $newCacheDir = Join-Path $CacheRoot ("{0}-{1}" -f $newVersion, $newShort8)
      $pending[$key] = [ordered]@{
        Engine = $eng
        OldRecord = $oldRec
        NewRecord = $newRecord
        NewVersion = $newVersion
        NewShort8 = $newShort8
        NewAssetUrl = $newAssetUrl
        ZipHash = $zipHash
        ZipSize = $zipSize
        Stage = $stage
        NewCacheDir = $newCacheDir
      }
    }

    # Build every rewritten file in memory and validate BEFORE any file OR cache placement.
    $newManifest = [ordered]@{}
    foreach ($prop in $Manifest.PSObject.Properties) { $newManifest[$prop.Name] = $prop.Value }
    foreach ($key in $pending.Keys) {
      $newManifest[$pending[$key].Engine.ManifestKey] = $pending[$key].NewRecord
    }
    $today = (Get-Date -Format 'yyyy-MM-dd')
    $urls = @()
    foreach ($key in $pending.Keys) { $urls += $pending[$key].NewAssetUrl }
    $comment = ('Pinned Chrome-for-Testing two-engine manifest for gladius (win64 only): chrome-headless-shell plus full Chromium. Hashes computed BY US on {0} from the real downloaded archive(s): {1}. hashed the zip with Get-FileHash SHA256, extracted with Expand-Archive, then hashed every extracted file with SHA256 and recorded sizes. The upstream CfT JSON endpoints carry NO sha256 field, so this file is the sole integrity root. scripts/fetch-chromium.ps1 verifies the zip AND every listed file (exact set, no extras) before provisioning, and re-verifies on reuse. Keep this file, the script constants, and the pinned versions in lockstep.' -f $today, ($urls -join ', '))
    $newManifest['_comment'] = $comment
    $json = $newManifest | ConvertTo-Json -Depth 8
    $json = $json -replace "`r`n", "`n"
    $json = $json -replace "`n", "`r`n"
    $parsedManifest = $json | ConvertFrom-Json
    foreach ($key in @('shell', 'chromium')) {
      $mk = $EngineTable[$key].ManifestKey
      if ($null -eq (Get-ManifestRecord $parsedManifest $mk)) {
        Write-Fail ('scripts\fetch-chromium.ps1: prepared manifest is missing {0}; wrote nothing.' -f $mk)
      }
    }

    $selfPath = $PSCommandPath
    if ([string]::IsNullOrWhiteSpace($selfPath)) { $selfPath = Join-Path $PSScriptRoot 'fetch-chromium.ps1' }
    $selfText = [System.IO.File]::ReadAllText($selfPath)
    $rsText = $rsTextOriginal
    foreach ($key in $pending.Keys) {
      $u = $pending[$key]
      $eng = $u.Engine
      $oldVer = $eng.PinnedVersion
      $oldSha = $eng.ExpectedZipSha256
      $oldSize = $eng.ExpectedZipSize
      $oldUrl = $eng.AssetUrl
      if ($key -eq 'shell') {
        $verVar = '$PinnedVersion'; $shaVar = '$ExpectedZipSha256'; $sizeVar = '$ExpectedZipSize'; $urlVar = '$AssetUrl'
      } else {
        $verVar = '$FullPinnedVersion'; $shaVar = '$FullExpectedZipSha256'; $sizeVar = '$FullExpectedZipSize'; $urlVar = '$FullAssetUrl'
      }
      $selfText = $selfText.Replace(('{0} = ''{1}''' -f $verVar, $oldVer), ('{0} = ''{1}''' -f $verVar, $u.NewVersion))
      $selfText = $selfText.Replace(('{0} = ''{1}''' -f $shaVar, $oldSha), ('{0} = ''{1}''' -f $shaVar, $u.ZipHash))
      $selfText = $selfText.Replace(('{0} = {1}' -f $sizeVar, $oldSize), ('{0} = {1}' -f $sizeVar, $u.ZipSize))
      $selfText = $selfText.Replace($oldUrl, $u.NewAssetUrl)

      if ($key -eq 'shell') {
        $oldShort = $oldSha.Substring(0, 8)
        $rsText = $rsText.Replace(('PINNED_CHROMIUM_VERSION: &str = "{0}"' -f $oldVer), ('PINNED_CHROMIUM_VERSION: &str = "{0}"' -f $u.NewVersion))
        $rsText = $rsText.Replace(('PINNED_ZIP_SHORT8: &str = "{0}"' -f $oldShort), ('PINNED_ZIP_SHORT8: &str = "{0}"' -f $u.NewShort8))
      } else {
        if ($hasSeparateFullVersion) {
          $fvn = $fullVersionMatch.Groups[1].Value
          $rsText = $rsText.Replace(('{0}: &str = "{1}"' -f $fvn, $oldVer), ('{0}: &str = "{1}"' -f $fvn, $u.NewVersion))
        }
        $oldFullShort = $oldSha.Substring(0, 8)
        $shortPattern = '(?m)(const\s+(\w+)\s*:\s*&str\s*=\s*")' + [regex]::Escape($oldFullShort) + '(";)'
        $shortMatches = [regex]::Matches($rsText, $shortPattern)
        $fullShortNames = @()
        foreach ($m in $shortMatches) {
          if ($m.Groups[2].Value -ne 'PINNED_ZIP_SHORT8') {
            $fullShortNames += $m.Groups[2].Value
            $rsText = $rsText.Replace($m.Value, ('const {0}: &str = "{1}";' -f $m.Groups[2].Value, $u.NewShort8))
          }
        }
        if ($fullShortNames.Count -eq 0) {
          Write-Fail ('scripts\fetch-chromium.ps1: runtime full-Chromium short pin constant (value {0}) not found in src/browser.rs; wrote nothing.' -f $oldFullShort)
        }
        $pending[$key]['FullShortNames'] = $fullShortNames
      }
    }

    # Validate rewritten texts before touching disk or caches.
    foreach ($key in $pending.Keys) {
      $u = $pending[$key]
      $eng = $u.Engine
      $verVar = if ($key -eq 'shell') { '$PinnedVersion' } else { '$FullPinnedVersion' }
      $shaVar = if ($key -eq 'shell') { '$ExpectedZipSha256' } else { '$FullExpectedZipSha256' }
      $sizeVar = if ($key -eq 'shell') { '$ExpectedZipSize' } else { '$FullExpectedZipSize' }
      if (-not $selfText.Contains(('{0} = ''{1}''' -f $verVar, $u.NewVersion)) -or
          -not $selfText.Contains(('{0} = ''{1}''' -f $shaVar, $u.ZipHash)) -or
          -not $selfText.Contains(('{0} = {1}' -f $sizeVar, $u.ZipSize)) -or
          -not $selfText.Contains($u.NewAssetUrl)) {
        Write-Fail ('scripts\fetch-chromium.ps1: self pin rewrite validation FAILED ({0}); wrote nothing.' -f $key)
      }
      if ($key -eq 'shell') {
        $newShellShort = $u.NewShort8
        if (-not $rsText.Contains(('PINNED_CHROMIUM_VERSION: &str = "{0}"' -f $u.NewVersion)) -or
            -not $rsText.Contains(('PINNED_ZIP_SHORT8: &str = "{0}"' -f $newShellShort))) {
          Write-Fail 'scripts\fetch-chromium.ps1: runtime shell pin rewrite validation FAILED; wrote nothing.'
        }
      } else {
        if ($hasSeparateFullVersion) {
          $fvn = $fullVersionMatch.Groups[1].Value
          if (-not $rsText.Contains(('{0}: &str = "{1}"' -f $fvn, $u.NewVersion))) {
            Write-Fail 'scripts\fetch-chromium.ps1: runtime full-Chromium version rewrite validation FAILED; wrote nothing.'
          }
        } else {
          $newShellVersion = if ($pending.Contains('shell')) { $pending['shell'].NewVersion } else { $EngineTable.shell.PinnedVersion }
          if ($u.NewVersion -ne $newShellVersion) {
            Write-Fail 'scripts\fetch-chromium.ps1: runtime shared version does not match updated full Chromium version; wrote nothing.'
          }
        }
        $okShort = $false
        foreach ($nm in $u.FullShortNames) {
          if ($rsText -match ('const\s+' + [regex]::Escape($nm) + '\s*:\s*&str\s*=\s*"' + [regex]::Escape($u.NewShort8) + '";')) { $okShort = $true }
        }
        if (-not $okShort) {
          Write-Fail 'scripts\fetch-chromium.ps1: runtime full-Chromium short8 rewrite validation FAILED; wrote nothing.'
        }
      }
    }

    # Place + verify every updated cache BEFORE rewriting manifest/script/runtime.
    foreach ($key in $pending.Keys) {
      $u = $pending[$key]
      $eng = $u.Engine
      $newCacheDir = $u.NewCacheDir
      $newRecord = $u.NewRecord
      $stage = $u.Stage
      if (Test-Path -LiteralPath $newCacheDir) {
        if (Test-RecordAgainstDir $newCacheDir $newRecord $eng.ExeRel $false) {
          Write-Host ('already present, verified: {0} matches the new pin; kept.' -f $newCacheDir)
          Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
        } elseif (-not $Force) {
          Write-Fail ('scripts\fetch-chromium.ps1: REFUSING: existing {0} cache at {1} does not match the new pin; wrote nothing to manifest/scripts/cache. Delete that directory, or re-run with -Force.' -f $key, $newCacheDir)
        } else {
          Write-Host ('-Force: removing mismatched cache at {0}' -f $newCacheDir)
          Remove-Item -LiteralPath $newCacheDir -Recurse -Force
          Move-Item -LiteralPath $stage -Destination $newCacheDir
        }
      } else {
        Move-Item -LiteralPath $stage -Destination $newCacheDir
      }
      if (-not (Test-RecordAgainstDir $newCacheDir $newRecord $eng.ExeRel $true)) {
        Write-Fail ('scripts\fetch-chromium.ps1: post-update verification FAILED ({0}); refusing to rewrite pins.' -f $key)
      }
    }

    # All verification passed: atomically replace the three files.
    Write-FilesAtomic @(
      [ordered]@{ Path = $ManifestPath; Text = $json },
      [ordered]@{ Path = $selfPath; Text = $selfText },
      [ordered]@{ Path = $browserRsPath; Text = $rsText }
    )
    Write-Host ('rewrote {0}' -f $ManifestPath)
    Write-Host 'updated pin constants in scripts/fetch-chromium.ps1'
    $rsCheck = [System.IO.File]::ReadAllText($browserRsPath)
    if ($rsCheck -ne $rsText) {
      Write-Fail 'scripts\fetch-chromium.ps1: runtime pin file did not retain rewritten constants; refusing.'
    }
    Write-Host 'updated runtime pin constants in src/browser.rs and validated'

    foreach ($key in $pending.Keys) {
      $u = $pending[$key]
      $oldRec = $u.OldRecord
      $oldVersion = $oldRec.version
      $oldFileCount = [long]$oldRec.fileCount
      $oldTotalSize = [long]$oldRec.totalSize
      $fileCount = [long]$u.NewRecord.fileCount
      $totalSize = [long]$u.NewRecord.totalSize
      $sizeDelta = $totalSize - $oldTotalSize
      $sign = if ($sizeDelta -ge 0) { '+' } else { '' }
      Write-Host ('browser bump ({0}): {1} -> {2}' -f $key, $oldVersion, $u.NewVersion)
      Write-Host ('file count ({0}): {1} -> {2}' -f $key, $oldFileCount, $fileCount)
      Write-Host ('total size ({0}): {1} -> {2} ({3}{4} bytes)' -f $key, $oldTotalSize, $totalSize, $sign, $sizeDelta)
      Write-Host ('zip sha256 ({0}): {1} size={2}' -f $key, $u.ZipHash, $u.ZipSize)
    }
    Write-Host 'chromium manifest updated and verified.'
  } finally {
    foreach ($s in $stages) {
      if ($s -and (Test-Path -LiteralPath $s)) {
        Remove-Item -LiteralPath $s -Recurse -Force -ErrorAction SilentlyContinue
      }
    }
    foreach ($z in $tmpZips) {
      if ($z -and (Test-Path -LiteralPath $z)) {
        Remove-Item -LiteralPath $z -Force -ErrorAction SilentlyContinue
      }
    }
  }
  exit 0
}

foreach ($key in $SelectedEngines) {
  Install-SelectedEngine $EngineTable[$key] $ManifestRecords[$key] $CacheRoot $SourcePath
}
exit 0
