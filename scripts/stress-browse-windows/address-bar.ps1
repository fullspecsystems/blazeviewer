# The names in the address bar: a click on each one lists that folder. The bar is clicked every -Step pixels, and what was listed is told in order from the left,
# so names that answer beside where they're drawn show up: compare with the picture. The last name and the room beside it open the field.
param([int]$Step=18,[string]$Path='one\Rock & Roll\i\a longer name')
. "$PSScriptRoot\common.ps1"
$c="$BF\c-bar-$PID"; $d="$c\$Path"; $null=New-Item -ItemType Directory -Force $d; & "$PSScriptRoot\corpus.ps1" -At "$BF\src-bar-$PID" -Big 0|Out-Null; $pic=(Get-ChildItem "$BF\src-bar-$PID\bf_a\pic01.png").FullName
# A picture in each folder, named after it, says which one is listed.
$at=$c; foreach($n in ,''+($Path -split '\\')){ if($n){$at="$at\$n"}; [IO.File]::Copy($pic,"$at\in $(Split-Path $at -Leaf).png") }
$o=@()
function Listed { $r=@(Get-Rows|Where-Object{$_ -like 'in *.png'}); if($r.Count){$r[0].Substring(3,$r[0].Length-7)}else{'(another folder)'} }
try{ Start-Bf $d "bar-$PID" 2100 900; Start-Sleep 1; Pic $Pane "bar-$PID"; $last=Split-Path $d -Leaf
 $e=New-Object B+RECT;$q=New-Object B+RECT;[void][B]::GetClientRect($Pane,[ref]$q);[void][B]::GetClientRect((Ctl 1),[ref]$e); $y=16+[int]($e.B/2); $was='';$from=0
 # From the right, so that only what's drawn is clicked: left of it are the folders of whoever uses the PC, and the run ends at the first of those.
 for($x=$q.R-36;$x -gt 300;$x-=$Step){ [B]::Click($Pane,$x,$y); $null=Wait-Until {(Ctl 12) -or (Listed) -ne $last} 500; if(Ctl 12){ $got="the field"; [B]::Key((Ctl 12),0x1B); Start-Sleep -Milliseconds 150 }else{ Start-Sleep -Milliseconds 120; $got=Listed }
  if($got -ne $was){ if($was){$o+="   $($from) to $($x+$Step): $was"}; $was=$got; $from=$x }; if($got -eq '(another folder)'){break}
  if($got -ne 'the field' -and $got -ne $last){ Go $d; $null=Wait-Until {(Listed) -eq $last} 2500; Start-Sleep -Milliseconds 150 } }
 $o+="   $from to ${x}: $was" }finally{ $o; "picture: $BF\bar-$PID.png"; "stop: $(Stop-Bf)" }
