# A photo that another program changes while Blaze shows it: when does the new picture come? Only keys and the window's title, no file browser, so it also runs with versions that have none.
#   inplace: the same file gets new contents (many programs save like this; NTFS doesn't move the folder's date for it)    renamed: the new contents come as a file of their own that takes the old one's name
param([ValidateSet('inplace','renamed')][string]$How='inplace',[switch]$Short,[switch]$Refresh)
. "$PSScriptRoot\common.ps1"; . "$PSScriptRoot\real.ps1"; Add-Type -AssemblyName System.Windows.Forms
$name="replaced-$How-$PID"; $top="$BF\c-$name"; $null=New-Item -ItemType Directory $top; $clock=[Diagnostics.Stopwatch]::StartNew()
function Note($t){ [Console]::WriteLine($t); Add-Content "$BF\$name.log" "$([int]$clock.ElapsedMilliseconds) $t" }
function Photo($colour){ $b=New-Object Drawing.Bitmap 900,600; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromName($colour)); $g.Dispose(); $m=New-Object IO.MemoryStream; $b.Save($m,[Drawing.Imaging.ImageFormat]::Png); $b.Dispose(); ,$m.ToArray() }
function Title { [B]::Text($Main) }
# The colour in the middle of the photo.
function Colour { $r=New-Object B+RECT; [void][B]::GetWindowRect($Main,[ref]$r); $b=New-Object Drawing.Bitmap 4,4; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen([int](($r.L+$r.R)/2),[int]($r.T+($r.B-$r.T)*0.6),0,0,$b.Size); $g.Dispose(); $c=$b.GetPixel(1,1); $b.Dispose(); if($c.R -gt 150 -and $c.G -lt 90 -and $c.B -lt 90){'red, the old one'}elseif($c.G -gt 90 -and $c.R -lt 90 -and $c.B -lt 90){'green, the new one'}elseif($c.B -gt 150 -and $c.R -lt 90){'blue, a neighbour'}else{"$($c.R) $($c.G) $($c.B)"} }
function Step($k,$n){ foreach($i in 1..$n){ $was=Title; [B]::Key($Main,$k); $null=Wait-Until {(Title) -ne $was} 2000; Start-Sleep -Milliseconds 250 }; Start-Sleep -Milliseconds 700 }
foreach($i in 1..40){ [IO.File]::WriteAllBytes("$top\p$('{0:d2}' -f $i).png",(Photo 'Blue')) }; [IO.File]::WriteAllBytes("$top\p02.png",(Photo 'Red')); $new=Photo 'Green'
$other=$null
try{ Note "== a photo replaced, $How"; Start-Bf "$top\p02.png" $name 1400 1000|ForEach-Object{ Note "   $_" }; Raise $Main; Start-Sleep -Milliseconds 800; Note "   $(Title): $(Colour)"; $d0=(Get-Item $top).LastWriteTime
 if($How -eq 'inplace'){ [IO.File]::WriteAllBytes("$top\p02.png",$new) }else{ [IO.File]::WriteAllBytes("$top\p02.tmp",$new); [IO.File]::Move("$top\p02.tmp","$top\p02.png",$true) }
 Note "   changed now; the folder's own date moved: $((Get-Item $top).LastWriteTime -ne $d0)"; Start-Sleep -Milliseconds 2500; Note "   2.5 s later: $(Colour)"
 $other=New-Object Windows.Forms.Form -Property @{Text='another program';StartPosition='Manual';Left=60;Top=60;Width=300;Height=150}; $other.Show(); Raise $other.Handle; [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 700; $away=[B]::Front() -ne $P.Id; $other.Hide(); [Windows.Forms.Application]::DoEvents(); Click-Title $Main; Start-Sleep -Milliseconds 2500; Note "   another window was in front ($away), and now Blaze again ($([B]::Front() -eq $P.Id)): $(Colour)"
 if($Short){ return }
 if($Refresh){ [B]::Key($Main,0x74); Start-Sleep -Milliseconds 2500; Note "   after F5, $(Title): $(Colour)"; return }
 Step 0x27 1; Step 0x25 1; Note "   one photo on and back, $(Title): $(Colour)"
 Step 0x27 30; Step 0x25 30; Note "   30 photos on and back, $(Title): $(Colour)"
 if(-not [B]::Alive($Main,2000)){ Note '   WRONG: no answer' } }catch{ Note "   SCRIPT BROKEN: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" }
finally{ if($other){ $other.Dispose() }; Stop-Bf|ForEach-Object{ Note "   $_" } }
