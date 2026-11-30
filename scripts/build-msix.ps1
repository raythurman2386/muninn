<#
.SYNOPSIS
Stage and pack Muninn as an MSIX, locally, without publishing anything.

.DESCRIPTION
Reads the workspace version from Cargo.toml, stamps packaging/windows/
Package.appxmanifest, copies the release exe plus the generated Store logos into
a staging layout, and calls the Microsoft WinApp CLI to produce an MSIX.

The default is an UNSIGNED package, which is what the Microsoft Store wants: the
Store re-signs MSIX packages after certification. Use -Sign with a PFX only for
sideload / winget testing, where a trusted signature is required.

Prerequisites:
    cargo build --release -p muninn-app
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/gen-store-assets.ps1
    winget install Microsoft.winappcli --source winget

Examples:
    # Generate a Store-ready (unsigned) package for a clean-VM test:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-msix.ps1

    # Generate the layout only, no WinApp CLI needed:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-msix.ps1 -SkipPack

    # Local signed sideload package:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-msix.ps1 -Sign -Cert .\devcert.pfx
#>
param(
    [string]$Exe = 'target\release\muninn.exe',
    [string]$OutputDir = 'dist',
    [string]$Template = 'packaging\windows\Package.appxmanifest',
    [string]$AssetsDir = 'packaging\windows\Assets',
    [string]$IdentityName,
    [string]$Publisher,
    [string]$PublisherDisplayName,
    [string]$DisplayName,
    [string]$StartName = 'Muninn',
    [switch]$Sign,
    [string]$Cert,
    [string]$CertPassword = 'password',
    [switch]$SkipPack,
    [switch]$ForStore,
    [string]$IdentityFile = '.huginn\msix-identity.json'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
function Resolve-FromRoot([string]$path) {
    if ([System.IO.Path]::IsPathRooted($path)) { return [System.IO.Path]::GetFullPath($path) }
    return [System.IO.Path]::GetFullPath((Join-Path $root $path))
}

$exeFull = Resolve-FromRoot $Exe
if (-not (Test-Path -LiteralPath $exeFull -PathType Leaf)) {
    throw "Missing release exe at $exeFull. Run: cargo build --release -p muninn-app"
}
$templateFull = Resolve-FromRoot $Template
$assetsFull = Resolve-FromRoot $AssetsDir
$outFull = Resolve-FromRoot $OutputDir
if (-not (Test-Path -LiteralPath $assetsFull -PathType Container)) {
    throw "Missing Store assets at $assetsFull. Run: powershell -File scripts/gen-store-assets.ps1"
}

# 0.12.3 -> 0.12.3.0; MSIX requires exactly four numeric components.
$cargo = Join-Path $root 'Cargo.toml'
$versionMatch = Select-String -LiteralPath $cargo -Pattern '(?m)^version = "(\d+\.\d+\.\d+)"' |
    Select-Object -First 1
if (-not $versionMatch) { throw "Could not read workspace version from $cargo" }
$version = "$($versionMatch.Matches[0].Groups[1].Value).0"

# A gitignored local identity file keeps repeated builds from retyping the
# Partner Center values. Explicit parameters win, then the identity file, then
# environment variables, then the local-test defaults.
$identityFileFull = Resolve-FromRoot $IdentityFile
$stored = $null
if (Test-Path -LiteralPath $identityFileFull -PathType Leaf) {
    $stored = Get-Content -LiteralPath $identityFileFull -Raw | ConvertFrom-Json
}
$displayNameFromConfig = $false
if (-not $IdentityName -and $env:MUNINN_STORE_IDENTITY_NAME) { $IdentityName = $env:MUNINN_STORE_IDENTITY_NAME }
if (-not $Publisher -and $env:MUNINN_STORE_PUBLISHER) { $Publisher = $env:MUNINN_STORE_PUBLISHER }
if (-not $PublisherDisplayName -and $env:MUNINN_STORE_PUBLISHER_DISPLAY_NAME) {
    $PublisherDisplayName = $env:MUNINN_STORE_PUBLISHER_DISPLAY_NAME
}
if (-not $DisplayName -and $env:MUNINN_STORE_DISPLAY_NAME) { $DisplayName = $env:MUNINN_STORE_DISPLAY_NAME }
if (-not $IdentityName -and $stored -and $stored.identityName) { $IdentityName = $stored.identityName }
if (-not $Publisher -and $stored -and $stored.publisher) { $Publisher = $stored.publisher }
if (-not $PublisherDisplayName -and $stored -and $stored.publisherDisplayName) {
    $PublisherDisplayName = $stored.publisherDisplayName
}
if (-not $DisplayName -and $stored -and $stored.displayName) {
    $DisplayName = $stored.displayName
    $displayNameFromConfig = $true
}
if (-not $IdentityName) { $IdentityName = 'RaymondThurman.Muninn' }
if (-not $Publisher) { $Publisher = 'CN=Muninn Publisher (local test)' }
if (-not $PublisherDisplayName) { $PublisherDisplayName = 'Muninn Publisher (local test)' }
if (-not $DisplayName) { $DisplayName = 'Muninn' }
if ($stored -and $stored.startName -and -not $PSBoundParameters.ContainsKey('StartName')) {
    $StartName = $stored.startName
}

if ($ForStore -and $IdentityName -eq 'RaymondThurman.Muninn') {
    throw 'For Store submission, pass -IdentityName or set MUNINN_STORE_IDENTITY_NAME.'
}
if ($ForStore -and ($Publisher -like '*local test*' -or $PublisherDisplayName -like '*local test*')) {
    throw 'For Store submission, pass -Publisher/-PublisherDisplayName exactly as shown in Partner Center.'
}
if ($ForStore -and -not $PSBoundParameters.ContainsKey('DisplayName') -and
        -not $env:MUNINN_STORE_DISPLAY_NAME -and -not $displayNameFromConfig) {
    throw 'For Store submission, pass -DisplayName with a name reserved in Partner Center.'
}
if ($Sign -and -not $Cert) { throw '-Sign requires -Cert <path-to-pfx>.' }

New-Item -ItemType Directory -Path $outFull -Force | Out-Null
$layout = Join-Path $outFull 'msix-layout'
if (Test-Path -LiteralPath $layout) { Remove-Item -LiteralPath $layout -Recurse -Force }
New-Item -ItemType Directory -Path $layout -Force | Out-Null
Copy-Item -LiteralPath $exeFull -Destination (Join-Path $layout 'muninn.exe')
Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $layout 'LICENSE.txt')
Copy-Item -LiteralPath $assetsFull -Destination (Join-Path $layout 'Assets') -Recurse

$xml = [System.IO.File]::ReadAllText($templateFull)
foreach ($pair in @(
        @{ Key = '@VERSION@'; Value = $version },
        @{ Key = '@IDENTITY_NAME@'; Value = $IdentityName },
        @{ Key = '@PUBLISHER@'; Value = $Publisher },
        @{ Key = '@PUBLISHER_DISPLAY_NAME@'; Value = $PublisherDisplayName },
        @{ Key = '@DISPLAY_NAME@'; Value = $DisplayName },
        @{ Key = '@START_NAME@'; Value = $StartName }
    )) {
    $xml = $xml.Replace($pair.Key, $pair.Value)
}
if ($xml -match '@[A-Z_]+@') {
    throw "Unreplaced manifest placeholder: $($Matches[0])"
}
$manifestFull = Join-Path $layout 'AppxManifest.xml'
[System.IO.File]::WriteAllText($manifestFull, $xml, (New-Object System.Text.UTF8Encoding($false)))

# Cheap local validation: well-formed XML and every referenced PNG exists.
[xml]$parsed = Get-Content -LiteralPath $manifestFull -Raw
foreach ($match in [regex]::Matches($xml, 'Assets\\[^"]+\.png')) {
    $asset = Join-Path $layout $match.Value.Replace('\', [System.IO.Path]::DirectorySeparatorChar)
    if (-not (Test-Path -LiteralPath $asset -PathType Leaf)) {
        throw "Manifest references missing asset: $($match.Value)"
    }
}
$identity = $parsed.Package.Identity
if ($identity.Version -ne $version -or $identity.Name -ne $IdentityName) {
    throw 'Stamped manifest identity does not match the requested values.'
}
Write-Host "Layout: $layout"
Write-Host "Identity: $($identity.Name) / $($identity.Publisher) / $version / x64"

if ($SkipPack) {
    Write-Host 'SkipPack set: no package was created. Use Add-AppxPackage after signing, or winapp pack manually.'
    exit 0
}

$winapp = Get-Command winapp -ErrorAction SilentlyContinue
if (-not $winapp) {
    throw 'WinApp CLI not found. Install it with: winget install Microsoft.winappcli --source winget'
}
$existing = @(Get-ChildItem -LiteralPath $outFull -Filter '*.msix' -File | ForEach-Object { $_.FullName })

Push-Location $outFull
try {
    if ($Sign) {
        & winapp pack $layout --manifest $manifestFull --cert (Resolve-FromRoot $Cert) --cert-password $CertPassword
    }
    else {
        & winapp pack $layout --manifest $manifestFull --no-sign
    }
    if ($LASTEXITCODE -ne 0) { throw "winapp pack failed with exit code $LASTEXITCODE" }
}
finally { Pop-Location }

$created = @(Get-ChildItem -LiteralPath $outFull -Filter '*.msix' -File |
        Where-Object { $existing -notcontains $_.FullName } |
        Sort-Object LastWriteTime -Descending)
if ($created.Count -eq 0) { throw 'winapp pack reported success but produced no .msix.' }

$suffix = if ($Sign) { 'signed' } else { 'unsigned-store' }
$target = Join-Path $outFull "Muninn-$($identity.Version)-x64-$suffix.msix"
Move-Item -LiteralPath $created[0].FullName -Destination $target -Force
Write-Host "Package: $target"
if (-not $Sign) {
    Write-Host 'Unsigned by design: the Microsoft Store re-signs MSIX after certification.'
    Write-Host 'For local install testing, generate a dev cert whose Publisher matches the manifest.'
}
