# Windows release: build -> installer (Inno Setup) -> SHA256. Output in dist\ (git-ignored).
#
#   powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
#
# Needs Inno Setup 6 (ISCC.exe). The files are not code-signed.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$cargo = Get-Content -Raw -Encoding UTF8 (Join-Path $Root "Cargo.toml")
if ($cargo -notmatch '(?ms)\[package\].*?^version\s*=\s*"([^"]+)"') { throw "No version in Cargo.toml" }
$Version = $Matches[1]
$nums = ($Version -replace '[-+].*$', '').Split('.') + @('0', '0', '0', '0')
$FileVersion = ($nums[0..3] -join '.')
Write-Host "==> AwayMenuBar $Version (file version $FileVersion)"

$Dist = Join-Path $Root "dist"
$Stage = Join-Path $Dist "stage"
if (Test-Path $Stage) { Remove-Item -Recurse -Force $Stage }
New-Item -ItemType Directory -Force $Stage | Out-Null

Write-Host "==> 1/3  cargo build --release"
& cmd /c "cargo build --release 2>&1"
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
Copy-Item (Join-Path $Root "target\release\AwayMenuBar.exe") $Stage
Copy-Item (Join-Path $Root "README.md") $Stage
Copy-Item (Join-Path $Root "CHANGELOG.md") $Stage

Write-Host "==> 2/3  Inno Setup"
$iscc = Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"
if (-not (Test-Path $iscc)) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
if (-not (Test-Path $iscc)) { throw "ISCC.exe (Inno Setup 6) not found" }
& $iscc /Q "/DMyAppVersion=$Version" "/DMyFileVersion=$FileVersion" "/DSourceDir=$Stage" "/DOutputDir=$Dist" (Join-Path $Root "installer\AwayMenuBar.iss")
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }
$Setup = Join-Path $Dist "AwayMenuBar-Setup-v$Version.exe"
Remove-Item -Recurse -Force $Stage

Write-Host "==> 3/3  SHA256"
$hash = (Get-FileHash -Algorithm SHA256 $Setup).Hash.ToLower()
[IO.File]::WriteAllLines((Join-Path $Dist "SHA256SUMS-windows.txt"), @("$hash  $([IO.Path]::GetFileName($Setup))"))
Write-Host "    $hash  $([IO.Path]::GetFileName($Setup))"
Write-Host "==> Done"
