# Delete with thousands of files selected, on this PC's own share (where nothing goes to the Recycle Bin) or on the drive itself. How long until something shows, until
# the question comes, and does the window answer meanwhile? The question is only ever answered with Esc: afterwards every file has to be there and still be selected.
param([ValidateSet('share','drive')][string]$On='share',[int]$Files=5000)
. "$PSScriptRoot\common.ps1"
$name="many-$On-$PID"; $c="$BF\c-$name"; $o=@("== many: $Files files, $On"); $checks=0; $bad=0
function Expect($what,$ok,$got){ $script:checks++; if($ok){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      $got"; if(-not $P.HasExited){ Pic $Main "$name-wrong$bad" } } }
if(Test-Path $c){ throw "$c is there already" }; $null=New-Item -ItemType Directory "$c\start","$c\all"
$b=New-Object Drawing.Bitmap 60,40; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::SteelBlue); $g.Dispose(); $m=New-Object IO.MemoryStream; $b.Save($m,[Drawing.Imaging.ImageFormat]::Png); $b.Dispose(); $png=$m.ToArray(); [IO.File]::WriteAllBytes("$c\start\one.png",$png)
foreach($i in 1..$Files){ $w=[IO.File]::Create("$c\all\p$($i.ToString('00000')).png"); $w.Write($png,0,$png.Length); $w.Write([BitConverter]::GetBytes([int]$i),0,4); $w.Close() }
$net=if($On -eq 'share'){ "\\localhost\$($c[0])$"+$c.Substring(2) }else{ $c }; if(-not (Test-Path $net)){ throw "this account can't open $net" }
function Count { @([IO.Directory]::EnumerateFiles("$script:c\all")).Count }
function Rows { [int][B]::Send($List,0x1004,0,0) }
function Marked { [int][B]::Send($List,0x1032,0,0) }
# The lower part of the window, where Blaze says things, as a number that changes with the picture.
function Look { $r=New-Object B+RECT;[void][B]::GetWindowRect($Main,[ref]$r); $b=New-Object Drawing.Bitmap ($r.R-$r.L),($r.B-$r.T); $g=[Drawing.Graphics]::FromImage($b); $dc=$g.GetHdc(); [void][B]::PrintWindow($Main,$dc,2); $g.ReleaseHdc($dc); $g.Dispose(); $s=New-Object Drawing.Bitmap $b,64,40; $b.Dispose(); $n=0L; foreach($y in 0..39){ foreach($x in 20..63){ $n=($n*31+$s.GetPixel($x,$y).ToArgb()) -band 0xFFFFFFFFFFFFL } }; $s.Dispose(); $n }
try{ Start-Bf "$net\start" $name 1800 1200|ForEach-Object{ $o+=$_ }; Start-Sleep 1
 foreach($round in 1,2){ $t=[Environment]::TickCount64; Go "$net\all"; $in=Wait-Until {(Rows) -ge $Files} 30000; $o+=" round ${round}: the folder is listed after $([Environment]::TickCount64-$t) ms with $(Rows) rows"; if(-not $in){ throw 'the folder is not listed' }; Start-Sleep 1
  if((Address).TrimEnd('\') -ine "$net\all"){ throw 'STOPPED: Blaze lists another folder' }
  $r=RowPt 3; [B]::Click($List,$r[0],$r[1]); Start-Sleep -Milliseconds 400; $a=[B]::Bar($Main).Keys|Where-Object{$_ -like 'Edit>Select All*'}|Select-Object -First 1; if($a){ $null=Cmd 'Edit>Select All*' }else{ $null=[B]::Chord($Main,$Main,'C',0x41) }; Start-Sleep 1; $n=Marked; $o+="   selected: $n"
  if($n -lt $Files){ $o+='   script: not all are selected' }
  $was=Look; $t=[Environment]::TickCount64; [B]::Key($Main,0x2E); $said=@(); $slow=0; $shot=0
  # Nothing is pressed while it looks. Each round asks the window for an answer, which shows whether it stands still.
  while(-not (Dialog) -and [Environment]::TickCount64-$t -lt 60000){ Stop-If-Used; $q=[Environment]::TickCount64; $null=[B]::Alive($Main,5000); $slow=[Math]::Max($slow,[Environment]::TickCount64-$q); $l=Look; if($l -ne $was){ $was=$l; $said+=[Environment]::TickCount64-$t; if($shot -lt 3){ $shot++; Pic $Main "$name-r$round-$shot" } }; Start-Sleep -Milliseconds 40 }
  $at=[Environment]::TickCount64-$t; $d=Dialog; $o+="   after Delete the picture changed at (ms): $($said -join ', '); the window took at most $slow ms to answer; pictures $name-r$round-*"
  Expect "the question comes, after $at ms" ([bool]$d) 'no question within a minute'
  if($d){ Start-Sleep -Milliseconds 700; Pic $d "$name-question$round"; [B]::Key($d,0x1B); $gone=Wait-Until {-not (Dialog)} 3000; Expect 'Esc closes it' $gone 'it stays'; Start-Sleep 1; Expect 'every file is still there' ((Count) -eq $Files) "$(Count) of $Files"; Expect 'and still selected' ((Marked) -eq $n) "$(Marked) of $n selected, $(Rows) rows" }
  Go "$net\start"; $null=Wait-Until {(Rows) -le 2} 5000; Start-Sleep -Milliseconds 700 }
}catch{ $o+="   script: $($_.ScriptStackTrace) $_" }finally{ if($P){ Stop-Bf|ForEach-Object{ $o+=$_ } }; $o+="$checks checks, $bad wrong; files on the disk: $(Count)"; $o|Set-Content "$BF\$name.txt"; $o }
