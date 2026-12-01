<#
.SYNOPSIS
Generate the MSIX / Microsoft Store logo PNGs from assets/logo.png.

.DESCRIPTION
Windows PowerShell 5.1 + System.Drawing is enough; no ImageMagick or SVG
rasterizer is required. The vector master is assets/logo.svg, but the committed
512x512 PNG is already the exact artwork used by the Linux icon and AppImage,
so scaling it keeps every package visually identical.

Run from the repository root:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/gen-store-assets.ps1
#>
param(
    [string]$Source = (Join-Path $PSScriptRoot '..\assets\logo.png'),
    [string]$AssetsDir = (Join-Path $PSScriptRoot '..\packaging\windows\Assets')
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$sourceFull = (Resolve-Path -LiteralPath $Source).Path
$outFull = [System.IO.Path]::GetFullPath($AssetsDir)
New-Item -ItemType Directory -Path $outFull -Force | Out-Null

$image = [System.Drawing.Image]::FromFile($sourceFull)

function Save-Scaled {
    param(
        [string]$Name,
        [int]$Width,
        [int]$Height,
        [switch]$Crop
    )
    $path = Join-Path $outFull ($Name + '.png')
    $bmp = New-Object System.Drawing.Bitmap($Width, $Height)
    try {
        $graphics = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
            $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
            $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
            $dest = New-Object System.Drawing.Rectangle(0, 0, $Width, $Height)
            if ($Crop) {
                # Center-crop the square source to the target aspect ratio.
                $ratio = [double]$Width / [double]$Height
                $cropH = [int][math]::Round($image.Height / $ratio)
                if ($cropH -gt $image.Height) { $cropH = $image.Height }
                $cropW = [int][math]::Round($cropH * $ratio)
                if ($cropW -gt $image.Width) {
                    $cropW = $image.Width
                    $cropH = [int][math]::Round($cropW / $ratio)
                }
                $srcRect = New-Object System.Drawing.Rectangle(
                    [int][math]::Floor(($image.Width - $cropW) / 2),
                    [int][math]::Floor(($image.Height - $cropH) / 2),
                    $cropW, $cropH)
                $graphics.DrawImage($image, $dest, $srcRect, [System.Drawing.GraphicsUnit]::Pixel)
            }
            else {
                $graphics.DrawImage($image, $dest, 0, 0, $image.Width, $image.Height,
                    [System.Drawing.GraphicsUnit]::Pixel)
            }
        }
        finally { $graphics.Dispose() }
        $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    }
    finally { $bmp.Dispose() }
}

# Manifest logos. The base file name has no scale qualifier; Windows looks for
# the .scale-NNN variants next to it at runtime.
$scales = @(
    @{ Scale = 100; Factor = 1.00 },
    @{ Scale = 125; Factor = 1.25 },
    @{ Scale = 150; Factor = 1.50 },
    @{ Scale = 200; Factor = 2.00 },
    @{ Scale = 400; Factor = 4.00 }
)

$squareSets = @(
    @{ Name = 'StoreLogo';          Size = 50 },
    @{ Name = 'Square44x44Logo';   Size = 44 },
    @{ Name = 'Square71x71Logo';   Size = 71 },
    @{ Name = 'Square150x150Logo'; Size = 150 },
    @{ Name = 'Square310x310Logo'; Size = 310 }
)
foreach ($set in $squareSets) {
    foreach ($scale in $scales) {
        $pixels = [int][math]::Round($set.Size * $scale.Factor)
        $name = if ($scale.Scale -eq 100) { $set.Name } else { "$($set.Name).scale-$($scale.Scale)" }
        Save-Scaled -Name $name -Width $pixels -Height $pixels
    }
}

foreach ($scale in $scales) {
    $w = [int][math]::Round(310 * $scale.Factor)
    $h = [int][math]::Round(150 * $scale.Factor)
    $name = if ($scale.Scale -eq 100) { 'Wide310x150Logo' } else { "Wide310x150Logo.scale-$($scale.Scale)" }
    Save-Scaled -Name $name -Width $w -Height $h -Crop
}

# Microsoft Store listing tile icon (square, 300x300).
Save-Scaled -Name 'StoreTile-300x300' -Width 300 -Height 300

# Taskbar / Start use exact target sizes, in both plated and unplated forms.
foreach ($size in @(16, 24, 32, 48, 256)) {
    Save-Scaled -Name "Square44x44Logo.targetsize-$size" -Width $size -Height $size
    Save-Scaled -Name "Square44x44Logo.targetsize-${size}_altform-unplated" -Width $size -Height $size
}

$image.Dispose()
$count = (Get-ChildItem -LiteralPath $outFull -Filter '*.png' -File).Count
Write-Host "Generated $count Store/logo PNGs in $outFull"
