# Build a multi-size icon.ico from the 256px master icon.png (vector re-render for small sizes).
# Sizes: 16,20,24,32,40,48,64,128 as 32bpp BMP entries + 256 as PNG entry.
# No third-party deps; uses .NET System.Drawing.
Add-Type -AssemblyName System.Drawing

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$master = Join-Path $root 'src-tauri\icons\icon.png'
if (-not (Test-Path $master)) { throw "missing $master" }

function New-IconBitmap([int]$size) {
  $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
  $g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $g.Clear([System.Drawing.Color]::Transparent)

  $k = $size / 256.0
  $d = 56.0 * 2 * $k
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $path.AddArc(0, 0, $d, $d, 180, 90)
  $path.AddArc($size - $d, 0, $d, $d, 270, 90)
  $path.AddArc($size - $d, $size - $d, $d, $d, 0, 90)
  $path.AddArc(0, $size - $d, $d, $d, 90, 90)
  $path.CloseFigure()

  $rect = New-Object System.Drawing.RectangleF(0, 0, $size, $size)
  $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
    $rect,
    [System.Drawing.Color]::FromArgb(217, 119, 87),
    [System.Drawing.Color]::FromArgb(155, 140, 255),
    55.0)
  $blend = New-Object System.Drawing.Drawing2D.ColorBlend(3)
  $blend.Colors = @(
    [System.Drawing.Color]::FromArgb(217, 119, 87),
    [System.Drawing.Color]::FromArgb(16, 163, 127),
    [System.Drawing.Color]::FromArgb(155, 140, 255))
  $blend.Positions = @(0.0, 0.5, 1.0)
  $brush.InterpolationColors = $blend
  $g.FillPath($brush, $path)

  $font = New-Object System.Drawing.Font('Segoe UI', [single](150.0 * $k), [System.Drawing.FontStyle]::Bold, [System.Drawing.GraphicsUnit]::Pixel)
  $sf = New-Object System.Drawing.StringFormat
  $sf.Alignment = [System.Drawing.StringAlignment]::Center
  $sf.LineAlignment = [System.Drawing.StringAlignment]::Center
  $textBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(238, 255, 255, 255))
  $layout = New-Object System.Drawing.RectangleF(0, [single](-8.0 * $k), [single]$size, [single]$size)
  $g.DrawString('T', $font, $textBrush, $layout, $sf)
  $g.Dispose()
  return $bmp
}

function Get-DibBytes([System.Drawing.Bitmap]$bmp) {
  $w = $bmp.Width; $h = $bmp.Height
  $rect = New-Object System.Drawing.Rectangle(0, 0, $w, $h)
  $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadOnly, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  try {
    $stride = $data.Stride
    $raw = New-Object byte[] ($stride * $h)
    [System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $raw, 0, $raw.Length)
  } finally { $bmp.UnlockBits($data) }

  $ms = New-Object System.IO.MemoryStream
  $bw = New-Object System.IO.BinaryWriter($ms)
  # BITMAPINFOHEADER (40 bytes), height doubled for XOR + AND masks
  $bw.Write([uint32]40)
  $bw.Write([int32]$w)
  $bw.Write([int32]($h * 2))
  $bw.Write([uint16]1)
  $bw.Write([uint16]32)
  $bw.Write([uint32]0)
  $xorSize = $w * $h * 4
  $andStride = [int]([math]::Ceiling($w / 32.0) * 4)
  $bw.Write([uint32]($xorSize + $andStride * $h))
  $bw.Write([int32]0); $bw.Write([int32]0); $bw.Write([uint32]0); $bw.Write([uint32]0)
  # XOR pixels: bottom-up BGRA
  for ($y = $h - 1; $y -ge 0; $y--) {
    $bw.Write($raw, $y * $stride, $w * 4)
  }
  # AND mask: all zeros (alpha channel carries transparency)
  $zeros = New-Object byte[] ($andStride * $h)
  $bw.Write($zeros)
  $bw.Flush()
  return $ms.ToArray()
}

function Get-PngBytes([System.Drawing.Bitmap]$bmp) {
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  return $ms.ToArray()
}

$sizes = @(16, 20, 24, 32, 40, 48, 64, 128)
$entries = New-Object System.Collections.ArrayList
foreach ($s in $sizes) {
  $bmp = New-IconBitmap $s
  [byte[]]$dib = Get-DibBytes $bmp
  [void]$entries.Add(@{ w = $s; h = $s; png = $false; bytes = $dib })
  $bmp.Dispose()
}
# 256 entry: reuse the existing master PNG bytes verbatim
$masterBytes = [System.IO.File]::ReadAllBytes($master)
[void]$entries.Add(@{ w = 256; h = 256; png = $true; bytes = $masterBytes })

$ms = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($ms)
$bw.Write([uint16]0)
$bw.Write([uint16]1)
$bw.Write([uint16]$entries.Count)
$offset = 6 + 16 * $entries.Count
foreach ($e in $entries) {
  $wByte = if ($e.w -ge 256) { 0 } else { $e.w }
  $hByte = if ($e.h -ge 256) { 0 } else { $e.h }
  $bw.Write([byte]$wByte)
  $bw.Write([byte]$hByte)
  $bw.Write([byte]0)
  $bw.Write([byte]0)
  $bw.Write([uint16]1)
  $bw.Write([uint16]32)
  $bw.Write([uint32]$e.bytes.Length)
  $bw.Write([uint32]$offset)
  $offset += $e.bytes.Length
}
foreach ($e in $entries) { $bw.Write($e.bytes) }
$bw.Flush()
$out = $ms.ToArray()

$targets = @((Join-Path $root 'src-tauri\icons\icon.ico'), (Join-Path $root 'build\icon.ico'))
$buildDir = Join-Path $root 'build'
if (-not (Test-Path $buildDir)) { New-Item -ItemType Directory -Path $buildDir | Out-Null }
foreach ($t in $targets) { [System.IO.File]::WriteAllBytes($t, $out); Write-Output ("wrote $t (" + $out.Length + " bytes, " + $entries.Count + " sizes)") }
