param($src, $out)
Add-Type -AssemblyName System.Drawing
$i = [System.Drawing.Icon]::ExtractAssociatedIcon($src)
if (-not $i) { exit 1 }
$b = $i.ToBitmap(); $o = New-Object System.Drawing.Bitmap 64, 64
$g = [System.Drawing.Graphics]::FromImage($o)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.DrawImage($b, 0, 0, 64, 64); $o.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
