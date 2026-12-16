<#
.SYNOPSIS
  Stage the bundled brain runtime into app-tauri\brain-runtime\:
  python.org embeddable Python + freefall + its hash-locked dependencies.

.DESCRIPTION
  1. Download python-<version>-embed-amd64.zip, check its SHA-256.
  2. Rewrite python*._pth so Lib\site-packages is on sys.path and `import site`
     runs (for .pth files such as pywin32's).
  3. Install the dependency wheels from scripts\brain-lock-windows.txt with
     --require-hashes --only-binary --no-deps (PyPI only, no pip config).
  4. Install this checkout (the brain) offline into the same site-packages.

  The Tauri bundle copies brain-runtime\ to $RESOURCE\brain\ (see
  app-tauri\tauri.conf.json), so a user installing the NSIS package needs no
  Python, no pip, no commands.

.EXAMPLE
  pwsh -NoProfile -File packaging/stage-brain.ps1 -HostPython python
#>
param(
  # Same pin as upstream clients\windows\packaging\build-msi.ps1.
  [ValidatePattern('^3\.\d+\.\d+$')] [string] $PythonVersion = "3.13.17",
  [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $PythonSha256 = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38",
  # A full Python of the same major.minor that runs pip (CI: actions/setup-python 3.13).
  [string] $HostPython = "python",
  [string] $OutDir = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Root = (Resolve-Path -LiteralPath (Join-Path $Here "..")).Path
if (-not $OutDir) { $OutDir = Join-Path $Root "app-tauri\brain-runtime" }

$Want = ($PythonVersion -split '\.')[0..1] -join '.'
$HostMinor = (& $HostPython -I -c "import sys; print('%d.%d' % sys.version_info[:2])").Trim()
if ($LASTEXITCODE -ne 0) { throw "cannot run the host Python '$HostPython'" }
if ($HostMinor -ne $Want) { throw "host Python is $HostMinor, need $Want like the embeddable Python" }

if (Test-Path -LiteralPath $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
$PyDir = Join-Path $OutDir "python"
New-Item -ItemType Directory -Force -Path $PyDir | Out-Null

Write-Host "1/4 embeddable Python $PythonVersion (SHA-256 pinned)"
$Zip = Join-Path ([IO.Path]::GetTempPath()) "python-$PythonVersion-embed-amd64.zip"
Invoke-WebRequest -Uri "https://www.python.org/ftp/python/$PythonVersion/python-$PythonVersion-embed-amd64.zip" -OutFile $Zip -UseBasicParsing
$Actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Zip).Hash
if ($Actual -ne $PythonSha256.ToUpperInvariant()) { throw "embeddable Python SHA-256 is $Actual, expected $PythonSha256" }
Expand-Archive -LiteralPath $Zip -DestinationPath $PyDir -Force
$Python = Join-Path $PyDir "python.exe"
if (-not (Test-Path -LiteralPath $Python)) { throw "no python.exe in the embeddable archive (use embed-amd64)" }

Write-Host "2/4 ._pth and site-packages"
$Pth = @(Get-ChildItem -LiteralPath $PyDir -Filter "python*._pth")
if ($Pth.Count -ne 1) { throw "expected one python*._pth file, found $($Pth.Count)" }
$StdlibZip = $Pth[0].BaseName + ".zip"
Set-Content -LiteralPath $Pth[0].FullName -Encoding ascii -Value @($StdlibZip, ".", "Lib\site-packages", "import site")
$SitePackages = Join-Path $PyDir "Lib\site-packages"
New-Item -ItemType Directory -Force -Path $SitePackages | Out-Null

Write-Host "3/4 dependencies (hash-locked wheels) and the brain"
$Lock = Join-Path $Root "scripts\brain-lock-windows.txt"
if (-not (Test-Path -LiteralPath $Lock)) { throw "missing $Lock (needed for the hash-locked install)" }
Get-ChildItem env: | Where-Object { $_.Name -like "PIP_*" } | ForEach-Object { Remove-Item -LiteralPath "env:$($_.Name)" }
$env:PIP_CONFIG_FILE = "nul"
$env:PIP_NO_INPUT = "1"
$Common = @("-I", "-m", "pip", "install", "--disable-pip-version-check", "--no-cache-dir", "--no-compile",
  "--no-warn-script-location", "--no-deps")
$Locked = @("--require-hashes", "--only-binary", ":all:", "--index-url", "https://pypi.org/simple", "-r", $Lock)

# Throwaway build venv: gives us setuptools (from the lock) to build the brain offline.
$BuildVenv = Join-Path ([IO.Path]::GetTempPath()) "sky-brain-build-venv"
if (Test-Path -LiteralPath $BuildVenv) { Remove-Item -LiteralPath $BuildVenv -Recurse -Force }
& $HostPython -I -m venv $BuildVenv
if ($LASTEXITCODE -ne 0) { throw "cannot create the build venv" }
$VPy = Join-Path $BuildVenv "Scripts\python.exe"

& $VPy @Common @Locked
if ($LASTEXITCODE -ne 0) { throw "pip could not install the locked wheels into the build venv" }
& $VPy @Common @Locked --target $SitePackages
if ($LASTEXITCODE -ne 0) { throw "pip could not install the locked wheels into site-packages" }
& $VPy @Common --target $SitePackages --no-build-isolation --no-index $Root
if ($LASTEXITCODE -ne 0) { throw "pip install of the brain failed" }
Remove-Item -LiteralPath $BuildVenv -Recurse -Force

# Strip build-machine leftovers the same way upstream's MSI build does.
Get-ChildItem -LiteralPath $SitePackages -Recurse -Filter "direct_url.json" | Remove-Item -Force
foreach ($Scripts in @((Join-Path $SitePackages "bin"), (Join-Path $PyDir "Scripts"))) {
  if (Test-Path -LiteralPath $Scripts) { Remove-Item -LiteralPath $Scripts -Recurse -Force }
}
Get-ChildItem -LiteralPath $PyDir -Recurse -Directory -Filter "__pycache__" | Remove-Item -Recurse -Force

Write-Host "4/4 verify the bundled brain imports"
& $Python -I -B -c "import freefall, mcp, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities; print('brain runtime ok')"
if ($LASTEXITCODE -ne 0) { throw "the bundled brain does not import" }

$Size = (Get-ChildItem -LiteralPath $OutDir -Recurse -File | Measure-Object -Property Length -Sum).Sum
Write-Host ("staged {0} ({1:N1} MB)" -f $OutDir, ($Size / 1MB))
