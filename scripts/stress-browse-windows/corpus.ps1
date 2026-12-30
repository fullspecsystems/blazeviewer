param([string]$At,[int]$Big=2500)
Add-Type -AssemblyName System.Drawing
if(Test-Path $At){Remove-Item -Recurse -Force $At}
function Pic($f,$i){ $b=New-Object Drawing.Bitmap (200+($i*37)%400),(150+($i*53)%300); $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(255,($i*67)%256,($i*131)%256,($i*29)%256)); $g.Dispose(); $t="$env:TEMP\bf-$PID.png"; $b.Save($t); $b.Dispose(); [IO.File]::Copy($t,$f,$true) }
foreach($d in 'bf_a','bf_b\bf_deep\bf_deeper','bf_empty','bf_big'){New-Item -ItemType Directory -Force "$At\$d"|Out-Null}
1..12|ForEach-Object{Pic "$At\bf_a\pic$('{0:00}' -f $_).png" $_}; 1..5|ForEach-Object{Pic "$At\bf_b\b$_.png" ($_+20)}; Pic "$At\bf_b\bf_deep\bf_deeper\x.png" 77
Pic "$At\bf_a\$('long name '*20).png" 3
Pic "$At\bf_a\$([char]0x05D0)$([char]0x05D1)$([char]0x05D2) $([char]0x0645)$([char]0x0631).png" 4
Pic "$At\bf_a\$([char]::ConvertFromUtf32(0x1F30A))$([char]::ConvertFromUtf32(0x1F468)) wave.png" 5
if($Big){1..$Big|ForEach-Object{[IO.File]::Copy("$At\bf_a\pic01.png","$At\bf_big\n$('{0:0000}' -f $_).png")}}
Compress-Archive -Path "$At\bf_b\b1.png","$At\bf_b\b2.png" -DestinationPath "$At\bf_zip.zip"
"corpus: $((Get-ChildItem -Recurse -File $At).Count) files"
