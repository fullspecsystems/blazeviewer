# Does every file command take the files it should? (task #414) Random states: checked files in three folders, a filter, selected rows, Browse shown or hidden, the keys by the photo
# or in the list. Then a random command by key, menu or button, carried out for real, and the disk is compared with the rule. Undo brings it back before the next one.
# The rule: by the photo it's the photo on screen. In the list it's the selected rows, and with none selected it's nothing. Checked files go only with a command that names them,
# and then all of them. More than one file is asked about first, and so is a single checked one that isn't in sight.
#   -Seed: another number, other choices    -Seconds    -Only: just these commands, such as "F2,Del"    -Grid: Browse as a grid. The two commands for checked files have keys here: Ctrl+Shift+J and Ctrl+Shift+U.
param([int]$Seed=1,[int]$Seconds=80,[string]$Only='',[switch]$Grid)
. "$PSScriptRoot\common.ps1"
$name="rules-$Seed-$PID"; $c="$BF\c-$name"; $o=@("== rules, seed $Seed"); $rnd=[Random]::new($Seed); $said=[Collections.Generic.List[string]]::new(); $bad=0; $tried=@{}; $n=0
$in=@{a='one';b='two';c='three'}; $k=0
foreach($l in 'a','b','c'){ $null=New-Item -ItemType Directory "$c\$($in[$l])"; foreach($i in 1..5){ $k++; $b=New-Object Drawing.Bitmap 500,330; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(30+($k*37)%200,40+($k*71)%200,40+($k*13)%200)); $q=New-Object Drawing.Font 'Segoe UI',90; $g.DrawString("$l$i",$q,[Drawing.Brushes]::White,40,80); $q.Dispose(); $g.Dispose(); $b.Save("$c\$($in[$l])\$l$i.png"); $b.Dispose() } }
$s0=Snap $c; $same='gone: [] new: [] other content: []'; $checks=[Collections.Generic.HashSet[string]]::new()
function Whole($f){ "$($in[$f.Substring(0,1)])\$f" }
function Now { Changed $script:s0 (Snap $script:c) }
# Who has the keys, as Blaze itself says it in the Edit menu. Windows' own focus doesn't tell: after a click in the list it's often the main window's.
function Keys-At { $f=[B]::Focus($Main); if($f -ne $List -and $f -ne $Main){ return "$([B]::Cls($f)) $([B]::GetDlgCtrlID($f))" }; $e=@([B]::BarItems($Main,'Edit')|ForEach-Object{ ($_ -split "`t")[0] }); if('Select All' -in $e){ 'list' }elseif('Check All' -in $e){ 'photo' }else{ "neither: $($e -join ' | ')" } }
function Current { if([B]::Text($Main) -match '^(\w\d\.png)'){ Whole $Matches[1] }else{ '' } }
function Selected { $i=[int][B]::Send($List,0x100C,-1,2); while($i -ge 0){ Whole ([B]::ItemText($List,$i,0)); $i=[int][B]::Send($List,0x100C,$i,2) } }
function Shown { [B]::IsWindowVisible($Pane) }
function By-Photo { [B]::Click($Main,1500,1080); Start-Sleep -Milliseconds 350 }
function Ctrl($key){ $null=[B]::Chord($Main,$Main,'C',$key); Start-Sleep -Milliseconds 450 }
function Item($like){ $bar=[B]::Bar($Main); $k=$bar.Keys|Where-Object{$_ -like $like}|Select-Object -First 1; if(-not $k){ return 'missing' }; $m,$i=$k -split '>'; if("[grey] $i" -in @([B]::BarItems($Main,$m)|ForEach-Object{ ($_ -split "`t")[0] })){ return 'gray' }; [B]::Post($Main,0x111,$bar[$k],0); 'sent' }
function Wrong($what){ $script:bad++; Pic $Main "$name-wrong$bad"; $script:o+="   WRONG: $what`n      before: $(@($said|Select-Object -Last 9) -join '; ')" }
function List-Of($set){ '['+(@($set|Sort-Object) -join ', ')+']' }
# How many are checked, as the File menu says it (since #414). -1: this build doesn't say it.
function Count-Now { $l=@([B]::BarItems($Main,'File')|Where-Object{$_ -like '*Rename*Checked File*'})[0]; if($l -match 'Rename (\d+) Checked'){ [int]$Matches[1] }elseif($l){ 0 }else{ -1 } }
# Does that agree with what was checked here? A single one missing after a deletion by the photo and its Undo is a known fault of builds before 1 January 2027.
function Same-Count($after,$maybe=''){ $k=Count-Now; if($k -lt 0 -or $k -eq $checks.Count){ return }; if($maybe -and $k -eq $checks.Count-1){ $null=$checks.Remove($maybe); $script:lost++; return }; if(Wait-Until {(Count-Now) -eq $script:checks.Count} 1500){ return }; Wrong "after ${after}: $(Count-Now) checked, and it should be $($checks.Count): $(List-Of $checks)"; throw 'the checks are not known any more' }
# One step to another state.
function Step { $what=@('go','row','row','row','more','more','check','check','check','all','photo','photo','filter','browse','next','uncheck')[$rnd.Next(16)]
 switch($what){
  'go'{ if(Shown){ $l='a','b','c'|Get-Random -SetSeed $rnd.Next(); Go "$c\$($in[$l])"; $null=Wait-Until {@(Get-Rows).Count -and @(Get-Rows)[0] -like "$l*"} 3000; $said.Add("to $($in[$l])") } }
  { $_ -in 'row','more' }{ $r=@(if(Shown){ Get-Rows }); if($r.Count){ $i=$rnd.Next($r.Count); $x,$y=RowPt $i; [B]::Click($List,$x,$y,$(if($what -eq 'more'){8}else{0})); $said.Add("$(if($what -eq 'more'){'Ctrl+'})click $($r[$i])") } }
  'check'{ $at=Keys-At; if($at -eq 'list'){ $r=@(Selected); Ctrl 0x4B; if($r.Count){ if(@($r|Where-Object{-not $checks.Contains($_)}).Count){ $r|ForEach-Object{ $null=$checks.Add($_) } }else{ $r|ForEach-Object{ $null=$checks.Remove($_) } } }; $said.Add("Ctrl+K in the list $(List-Of $r)") }elseif($at -eq 'photo'){ $r=Current; if($r){ Ctrl 0x4B; if(-not $checks.Remove($r)){ $null=$checks.Add($r) }; $said.Add("Ctrl+K by the photo $r") } } }
  'all'{ $at=Keys-At; if($at -eq 'photo'){ $r=Current; if($r){ Ctrl 0x41; $l=(Split-Path $r -Leaf).Substring(0,1); 1..5|ForEach-Object{ $null=$checks.Add((Whole "$l$_.png")) }; $said.Add("Ctrl+A by the photo $r") } }elseif($at -eq 'list'){ Ctrl 0x41; $said.Add('Ctrl+A in the list') } }
  'photo'{ By-Photo; $said.Add('click on the photo') }
  'filter'{ if((Shown) -and (Ctl 4)){ $t='','1','a','5','zz','.png'|Get-Random -SetSeed $rnd.Next(); [B]::SetText((Ctl 4),$t); $said.Add("filter '$t'") } }
  'browse'{ $null=Item 'View>Browse'; Start-Sleep -Milliseconds 500; Find-Bf; $said.Add("Browse $(if(Shown){'shown'}else{'hidden'})") }
  'next'{ if((Keys-At) -eq 'photo'){ [B]::Key($Main,0x27); $said.Add('Right') } }
  'uncheck'{ if($rnd.Next(3) -eq 0){ By-Photo; if((Item 'Edit>Uncheck All*') -eq 'sent'){ $checks.Clear(); $said.Add('Uncheck All') } } }
 }; Start-Sleep -Milliseconds 550; Same-Count $said[$said.Count-1] }
# Back to where it was.
function Undone($what){ $t0=[Environment]::TickCount64; $r=''; while($r -ne 'sent' -and [Environment]::TickCount64-$t0 -lt 8000){ $title=(@([B]::BarItems($Main,'Edit')|Where-Object{$_ -like '*Undo*'})[0] -split "`t")[0]; $r=Item 'Edit>Undo*'; $sent=[Environment]::TickCount64; if($r -ne 'sent'){ Start-Sleep -Milliseconds 200 } }; $t=[Environment]::TickCount64-$t0; if($t -gt 1500){ $script:o+="   Undo of ${what}: $r after $t ms" }
 if($r -eq 'sent' -and -not (Wait-Until {(Now) -eq $script:same} 1200)){ Pic $Main "$name-undo$n" }
 if($r -ne 'sent' -or -not (Wait-Until {(Now) -eq $script:same} 6000)){ Wrong "Undo of $what ('$title', $r after $t ms$(if($what -match '^(F2|Rename)'){", Undo $($sent-$ret) ms after Return"})): $(Now); the Edit menu: $(@([B]::BarItems($Main,'Edit'))[0]); picture undo$n"; throw 'the files are not all back' }; Start-Sleep -Milliseconds 600 }
function Gone-Is($what,$want){ $script:is="gone: $(List-Of $want) new: [] other content: []"; $null=Wait-Until {(Now) -ne $script:same} 2500; $null=Wait-Until {(Now) -eq $script:is} 6000; Start-Sleep -Milliseconds 450; $got=Now; if($got -ne $is){ Wrong "${what}: $got, and it should be $(List-Of $want)" }; if($got -ne $same){ Undone $what } }
function Nothing($what){ Start-Sleep -Milliseconds 1100; $d=Dialog; if($d){ Wrong "${what}: a window '$([B]::Text($d))' where nothing should happen"; Pic $d "$name-wrong$bad-window"; [B]::Key($d,0x1B); Start-Sleep -Milliseconds 600 }; $f=Field $List; if($f -ne [IntPtr]::Zero -and (Shown)){ Wrong "${what}: a field with '$([B]::Text($f))' where nothing should happen"; [B]::Key($f,0x1B); Start-Sleep -Milliseconds 400 }; $g=Now; if($g -ne $same){ Wrong "${what}: $g, and nothing should happen"; Undone $what } }
function Asked($what,$want){ if(-not (Wait-Until {Dialog} 2500)){ Wrong "$what $(List-Of $want): no question"; if((Now) -ne $same){ Undone $what }; return }; Start-Sleep -Milliseconds 350; if((Now) -ne $same){ Wrong "${what}: gone before the answer: $(Now)" }; [B]::Key((Dialog),0x0D); Gone-Is $what $want }
function Try-One { $cmd=@($Only -split ','|Where-Object{$_}); if(-not $cmd.Count){ $cmd='F2','Rename','Advanced','Del','Delete','button','Checked','DelKey','bar','F2','Del','RenChecked','RenKey' }; $cmd=$cmd[$rnd.Next($cmd.Count)]
 $at=Keys-At; if($at -notin 'list','photo'){ By-Photo; $at=Keys-At }; $e=@(if($at -eq 'list'){ Selected }else{ Current })|Where-Object{$_}; $e=@($e); $all=@($checks); $cur=Current
 $what="$cmd, keys in the $at$(if($at -eq 'list'){", selected $(List-Of $e)"}), on screen $cur, checked $(List-Of $all)$(if(-not (Shown)){', Browse hidden'}else{", listed $(@(Get-Rows).Count)"})"; $script:n++; $tried[$cmd]++; $said.Add("[$cmd]"); $b0=$bad
 switch($cmd){
  { $_ -in 'F2','Rename','Advanced' }{
   if($cmd -eq 'F2'){ [B]::Key($Main,0x71) }else{ $r=Item $(if($cmd -eq 'Rename'){'File>Rename*'}else{'File>Advanced*'}); if($r -ne 'sent'){ $ok=if($cmd -eq 'Rename'){ -not $e.Count }else{ $e.Count -ne 1 }; if(-not $ok){ Wrong "${what}: $r in the menu" }; return } }
   if(-not $e.Count){ Nothing $what; return }
   if($e.Count -gt 1 -or $cmd -eq 'Advanced'){ if(-not (Wait-Until {Dialog} 2500)){ Wrong "${what}: no window"; return }; $null=Wait-Until {[B]::Text((Dialog)) -like 'Rename * File*'} 1500; $d=Dialog; $t=[B]::Text($d); $w=if($e.Count -eq 1){'Rename 1 File'}else{"Rename $($e.Count) Files"}; if($t -ne $w){ Wrong "${what}: the window '$t', and it should be '$w'"; Pic $d "$name-wrong$bad-window" }; [B]::Key($d,0x1B); $null=Wait-Until {-not (Dialog)} 2500; Start-Sleep -Milliseconds 400; return }
   $to="q$n"
   if($at -eq 'list'){ if(-not (Wait-Until {(Field $List) -ne [IntPtr]::Zero} 2500)){ $d=Dialog; Wrong "${what}: no field in the list$(if($d){", but a window '$([B]::Text($d))'"})"; if($d){ Pic $d "$name-wrong$bad-window"; [B]::Key($d,0x1B); Start-Sleep -Milliseconds 500 }; return }; $f=Field $List; [B]::SetText($f,"$to.png"); [B]::Send($f,0xB1,2,2)|Out-Null; Start-Sleep -Milliseconds 150; [B]::Key($f,0x0D); $script:ret=[Environment]::TickCount64 }
   else{ if(-not (Wait-Until {Dialog} 2500)){ Wrong "${what}: no window"; return }; Start-Sleep -Milliseconds 800; $d=Dialog; $t=[B]::Text($d); if($t -ne 'Rename'){ Wrong "${what}: the window '$t', and it should be 'Rename'"; Pic $d "$name-wrong$bad-window"; [B]::Key($d,0x1B); $null=Wait-Until {-not (Dialog)} 2500; Start-Sleep -Milliseconds 400; return }; Type-In $d $to 20; Start-Sleep -Milliseconds 200; [B]::Key($d,0x0D); $script:ret=[Environment]::TickCount64 }
   $null=Wait-Until {(Now) -ne $script:same} 3000; Start-Sleep -Milliseconds 400; $got=Now; $is="gone: $(List-Of $e) new: [$(Split-Path $e[0])\$to.png] other content: []"; if($got -ne $is){ Wrong "${what}: $got, and it should be $is" }; if($got -ne $same){ Undone $what }elseif(Dialog){ [B]::Key((Dialog),0x1B); Start-Sleep -Milliseconds 400 } }
  { $_ -in 'Del','Delete','button' }{
   if($cmd -eq 'Del'){ [B]::Key($Main,0x2E) }elseif($cmd -eq 'Delete'){ $r=Item 'File>Delete'; if($r -ne 'sent'){ if($e.Count){ Wrong "${what}: $r in the menu" }; return } }else{ $x,$y=In-Picture 1034 140; foreach($t in 1..3){ [B]::Tap($Main,$x,$y); if((Wait-Until {(Dialog) -or (Now) -ne $script:same} 1100) -or -not $e.Count){ break }; if((Keys-At) -ne $at){ $said.Add('the click missed the button'); return } } }
   if(-not $e.Count){ Nothing $what }elseif($e.Count -gt 1){ Asked $what $e }else{ if((Wait-Until {(Dialog) -or (Now) -ne $script:same} 2500) -and (Dialog)){ Wrong "${what}: asks about a single one"; [B]::Key((Dialog),0x1B); Start-Sleep -Milliseconds 500; return }; Gone-Is $what $e; if($at -eq 'photo' -and $checks.Contains($e[0])){ if((Count-Now) -lt 0){ $null=$checks.Remove($e[0]); $script:lost++ }else{ Same-Count $what $e[0] } } } }
  { $_ -in 'RenChecked','RenKey' }{
   if($cmd -eq 'RenKey'){ $null=[B]::Chord($Main,$Main,'CS',0x4A) }else{ $r=Item 'File>Rename*Checked File*'; $l=@([B]::BarItems($Main,'File')|Where-Object{$_ -like '*Rename*Checked File*'})[0]; $w=if($all.Count -eq 1){'Rename 1 Checked File'}elseif($all.Count){"Rename $($all.Count) Checked Files"}else{'Rename Checked Files'}; if($l -notlike "*$w*"){ Wrong "${what}: the menu says '$l', and it should be '$w'" }; if($r -ne 'sent'){ if($all.Count){ Wrong "${what}: $r in the menu" }; return } }
   if(-not $all.Count){ Nothing $what; return }; if(-not (Wait-Until {Dialog} 2500)){ Wrong "${what}: no window"; return }; $null=Wait-Until {[B]::Text((Dialog)) -like 'Rename * File*'} 1500; $d=Dialog; $t=[B]::Text($d); $w=if($all.Count -eq 1){'Rename 1 File'}else{"Rename $($all.Count) Files"}; if($t -ne $w){ Wrong "${what}: the window '$t', and it should be '$w'"; Pic $d "$name-wrong$bad-window" }; [B]::Key($d,0x1B); $null=Wait-Until {-not (Dialog)} 2500; Start-Sleep -Milliseconds 400 }
  { $_ -in 'Checked','bar','DelKey' }{
   # In sight is what is on screen or has a row that can be seen. With Browse hidden only the photo counts (31 December 2026). All rows of this test fit.
   $rows=@(if(Shown){ Get-Rows|ForEach-Object{ Whole $_ } }); $sight=$all.Count -eq 1 -and ($all[0] -eq $cur -or $all[0] -in $rows)
   if($cmd -eq 'bar'){ if(-not (Shown) -or -not $all.Count){ $said.RemoveAt($said.Count-1); $tried[$cmd]--; return }; $r=New-Object B+RECT; [void][B]::GetWindowRect($List,[ref]$r); $q=New-Object B+RECT; [void][B]::GetWindowRect($Pane,[ref]$q); $s=[B]::GetDpiForWindow($Main)/96; $wide=($r.R-$r.L)/$s -ge 440; [B]::Click($Pane,[int]($r.R-$q.L-$s*$(if($wide){55}else{25})),[int]($r.B-$q.T+$s*$(if($wide){18}else{48}))) }
   elseif($cmd -eq 'DelKey'){ $null=[B]::Chord($Main,$Main,'CS',0x55); if(-not $all.Count){ Nothing $what; return } }
   else{ $r=Item 'File>Move*Checked*to Recycle Bin*'; if($r -eq 'missing'){ $r=Item 'File>Delete*Checked*' }; if($r -ne 'sent'){ if($all.Count){ Wrong "${what}: $r in the menu" }; return }; if(-not $all.Count){ Wrong "${what}: not gray with nothing checked"; Nothing $what; return } }
   if($sight){ if((Wait-Until {(Dialog) -or (Now) -ne $script:same} 2500) -and (Dialog)){ Wrong "${what}: asks about a single one in sight"; [B]::Key((Dialog),0x1B); Start-Sleep -Milliseconds 500; return }; Gone-Is $what $all }else{ Asked $what $all } }
 }
 }

$null=New-Item -ItemType Directory -Force "$BF\prof-$name\BlazeViewer"; [IO.File]::WriteAllLines("$BF\prof-$name\BlazeViewer\keymap.toml",[string[]]@('version = 3','[keys]','rename_checked = ["Ctrl+Shift+J"]','delete_selected = ["Ctrl+Shift+U"]'))
try{ Start-Bf "$c\one" $name 1800 1200|ForEach-Object{ $o+=$_ }; Start-Sleep -Milliseconds 1200; Find-Bf; if($Grid){ $null=Item 'View>Browse as Grid*'; Start-Sleep -Milliseconds 900; Find-Bf }; $end=[Environment]::TickCount64+1000*$Seconds
 while([Environment]::TickCount64 -lt $end -and $bad -lt 8){ $P.Refresh(); if($P.HasExited){ throw 'Blaze has ended' }; foreach($i in 1..$rnd.Next(2,6)){ Step }; Try-One } }
catch{ $o+="STOPPED: $($_.Exception.Message) ($(($_.ScriptStackTrace -split "`n")[0..1] -join ' < '))`n   before: $(@($said|Select-Object -Last 9) -join '; ')" }
finally{ if($P){ if(-not $P.HasExited){ try{ if(Dialog){ [B]::Key((Dialog),0x1B); Start-Sleep -Milliseconds 400 }; By-Photo; $null=Item 'Edit>Uncheck All*'; Start-Sleep -Milliseconds 500 }catch{} }; Stop-Bf|ForEach-Object{ $o+=$_ } } }
$o+="$n commands ($(@($tried.Keys|Sort-Object|ForEach-Object{"$_ $($tried[$_])"}) -join ', ')), $bad wrong. Checks that a deletion by the photo and its Undo lose (a known fault): $([int]$lost). On the disk at the end: $(Now)"; $o|Set-Content "$BF\$name.txt"; $o
