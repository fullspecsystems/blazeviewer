# Checks and Undo (task #414). marks: a checked photo is deleted and brought back, or renamed and back: is it still checked? By the photo and in the list.
# after: a photo that was deleted and brought back gets another name, and that's undone, too.
# soon: Undo at once after a renaming, while something older could be undone, too. It has to undo the renaming, or wait, and never the older step.
param([ValidateSet('marks','soon','after')][string]$Case='marks')
. "$PSScriptRoot\common.ps1"
$name="marks-$Case-$PID"; $c="$BF\c-$name"; $o=@("== marks $Case"); $bad=0; $checks=0; $k=0
foreach($d in 'one','two'){ $null=New-Item -ItemType Directory "$c\$d"; foreach($i in 1..5){ $k++; $b=New-Object Drawing.Bitmap 400,260; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(20*$k,90,160)); $g.Dispose(); $b.Save("$c\$d\$($d.Substring(0,1))$i.png"); $b.Dispose() } }
$s0=Snap $c; $same='gone: [] new: [] other content: []'
function Now { Changed $script:s0 (Snap $script:c) }
function Expect($what,$got,$want){ $script:checks++; if("$got" -eq "$want"){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      got: $got`n      want: $want"; Pic $Main "$name-wrong$bad" } }
function By-Photo { [B]::Click($Main,1500,1080); Start-Sleep -Milliseconds 400 }
function Edit-Undo { (([B]::BarItems($Main,'Edit')|Where-Object{$_ -like '*Undo*'}|Select-Object -First 1) -split "`t")[0] }
function Menu($like){ $bar=[B]::Bar($Main); $n=$bar.Keys|Where-Object{$_ -like $like}|Select-Object -First 1; if($n){ [B]::Post($Main,0x111,$bar[$n],0) }else{ $script:o+="   script: no $like" } }
function Click-Row($f){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$f)); [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 500 }
# How many are checked: the File menu says it for the folder two, where none of them is.
function Checked { Go "$c\two"; $null=Wait-Until {'t1.png' -in @(Get-Rows)} 3000; Start-Sleep -Milliseconds 700; $m=@([B]::BarItems($Main,'File')|Where-Object{$_ -like '*Move*Checked File*Here*'})[0]; $r=if($m -match 'Move (\d+) Checked'){ [int]$Matches[1] }else{ 0 }; Go "$c\one"; $null=Wait-Until {'o1.png' -in @(Get-Rows)} 3000; Start-Sleep -Milliseconds 500; $r }
function Back($what){ $null=Wait-Until {(Edit-Undo) -like 'Undo*'} 4000; $t=Edit-Undo; Menu 'Edit>Undo*'; $null=Wait-Until {(Now) -eq $script:same} 6000; Expect "$what is undone ('$t')" (Now) $same; Start-Sleep -Milliseconds 700 }
function Fresh($first){ By-Photo; Menu 'Edit>Uncheck All*'; Start-Sleep -Milliseconds 500; Go "$c\one"; $null=Wait-Until {'o1.png' -in @(Get-Rows)} 3000; Click-Row $first }
try{ Start-Bf "$c\one" $name 1800 1200|ForEach-Object{ $o+=$_ }; Start-Sleep -Milliseconds 1200; Find-Bf
 if($Case -eq 'marks'){
  foreach($way in 'Del by the photo','Del in the list','F2 by the photo','F2 in the list','Shift+1 by the photo'){ if($way -like 'Shift*'){ continue }; Fresh 'o2.png'; By-Photo; $null=[B]::Chord($Main,$Main,'C',0x41); Start-Sleep -Milliseconds 700; $n0=Checked; Click-Row 'o2.png'; if($way -like '*photo'){ By-Photo }
   if($way -like 'Del*'){ [B]::Key($Main,0x2E) }else{ [B]::Key($Main,0x71); if($way -like '*photo'){ $null=Wait-Until {Dialog} 2500; Start-Sleep -Milliseconds 800; Type-In (Dialog) 'new' 20; Start-Sleep -Milliseconds 200; [B]::Key((Dialog),0x0D) }else{ $null=Wait-Until {(Field $List) -ne [IntPtr]::Zero} 2500; $f=Field $List; [B]::SetText($f,'new.png'); [B]::Send($f,0xB1,2,2)|Out-Null; Start-Sleep -Milliseconds 150; [B]::Key($f,0x0D) } }
   $null=Wait-Until {(Now) -ne $script:same} 4000; Start-Sleep -Milliseconds 1500; $o+="   ${way}: $(Now), $n0 checked before"; $n1=Checked; Back $way; $n2=Checked; $o+="      checked: $n0 before, $n1 after it, $n2 after Undo"; Expect "$way and Undo: as many checked as before" $n2 $n0 } }
 elseif($Case -eq 'after'){ $tries=0
  foreach($hidden in $false,$true){ foreach($first in 'Del by the photo','Del in the list','Delete Checked','nothing'){ foreach($by in 'key','menu'){ if($hidden -and $first -like '*list'){ continue }; $tries++; Fresh 'o2.png'; if($hidden){ Menu 'View>Browse'; Start-Sleep -Milliseconds 900 }; if($first -notlike '*list'){ By-Photo }
   if($first -like 'Del *'){ [B]::Key($Main,0x2E) }elseif($first -like '*Checked'){ $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 500; Menu 'File>*Checked*Recycle Bin*'; if((Now) -eq $same){ Menu 'File>Delete*Checked*' } }
   if($first -ne 'nothing'){ $null=Wait-Until {(Now) -ne $script:same} 4000; Start-Sleep -Milliseconds 900; Back $first }; By-Photo; $t0=[B]::Text($Main)
   [B]::Key($Main,0x71); $null=Wait-Until {Dialog} 2500; Start-Sleep -Milliseconds 800; if(-not (Dialog)){ $o+="   script: no Rename window after $first"; continue }; Type-In (Dialog) "new$tries" 20; Start-Sleep -Milliseconds 200; [B]::Key((Dialog),0x0D); $null=Wait-Until {(Now) -ne $script:same} 3000; $null=Wait-Until {(Edit-Undo) -like 'Undo Rename*'} 3000; Start-Sleep -Milliseconds 300
   $did=Now; $title=Edit-Undo; if($by -eq 'key'){ $null=[B]::Chord($Main,$Main,'C',0x5A) }else{ Menu 'Edit>Undo*' }; foreach($i in 1..3){ Start-Sleep -Milliseconds 500; if($i -eq 2){ Pic $Main "$name-$tries" } }; $null=Wait-Until {(Now) -eq $script:same} 4000; $got=Now
   Expect "after $first$(if($hidden){', Browse hidden'}), $t0 renamed, Undo by $by" "$got; the menu '$title' then '$(Edit-Undo)'; picture $tries" $(if($got -eq $same){"$got; the menu '$title' then '$(Edit-Undo)'; picture $tries"}else{$same}); if($got -ne $same){ $o+="      it was: $did"; Rename-Item "$c\one\new$tries.png" 'o2.png'; Start-Sleep 2 }
   if($hidden){ Menu 'View>Browse'; Start-Sleep -Milliseconds 900; Find-Bf } } } } }
 else{
  foreach($wait in 0,100,300,600,1500){ foreach($way in 'photo','list'){ Fresh 'o2.png'; By-Photo; $null=[B]::Chord($Main,$Main,'C',0x41); Start-Sleep -Milliseconds 800; $older=Edit-Undo; if($way -eq 'list'){ Click-Row 'o2.png' }
   [B]::Key($Main,0x71); if($way -eq 'photo'){ $null=Wait-Until {Dialog} 2500; Start-Sleep -Milliseconds 800; Type-In (Dialog) 'new' 20; Start-Sleep -Milliseconds 200; [B]::Key((Dialog),0x0D) }else{ $null=Wait-Until {(Field $List) -ne [IntPtr]::Zero} 2500; $f=Field $List; [B]::SetText($f,'new.png'); [B]::Send($f,0xB1,2,2)|Out-Null; Start-Sleep -Milliseconds 150; [B]::Key($f,0x0D) }
   $sw=[Diagnostics.Stopwatch]::StartNew(); while($sw.ElapsedMilliseconds -lt 4000 -and -not (Test-Path "$c\one\new.png")){ Start-Sleep -Milliseconds 5 }; Start-Sleep -Milliseconds $wait; $title=Edit-Undo; $null=[B]::Chord($Main,$Main,'C',0x5A); Start-Sleep -Milliseconds 2500; $got=Now; $o+="   ${way}, Ctrl+Z after $wait ms: the menu said '$title' then (before the renaming '$older'), now '$(Edit-Undo)', '$([B]::Text($Main))'"
   Expect "the renaming is undone, or nothing is" $(if($got -eq $same){'undone'}elseif((Edit-Undo) -like 'Undo Rename*'){'nothing, still possible'}else{"$got, and the menu says '$(Edit-Undo)'"}) 'undone'
   if($got -ne $same){ foreach($t in 1..3){ if((Now) -ne $same -and (Edit-Undo) -like 'Undo*'){ Menu 'Edit>Undo*'; Start-Sleep 2 } }; if((Now) -ne $same){ $o+="      can't be undone any more: $(Now)"; Rename-Item "$c\one\new.png" 'o2.png'; Start-Sleep 2 } } } } }
}catch{ $o+="STOPPED: $($_.Exception.Message) ($(($_.ScriptStackTrace -split "`n")[0..1] -join ' < '))" }
finally{ if($P){ try{ By-Photo; Menu 'Edit>Uncheck All*'; Start-Sleep -Milliseconds 500 }catch{}; Stop-Bf|ForEach-Object{ $o+=$_ } } }
$o+="$checks checks, $bad wrong. On the disk at the end: $(Now)"; $o|Set-Content "$BF\$name.txt"; $o
