# One command, every way to give it: the key, the menu bar, the row's own menu, the toolbar, and the menu of the photo. Selected in the list is a folder, one
# file or several, and another photo is on screen. Only the photo's own menu is about the photo. -In: the list is a folder, the checked files, or two
# folders viewed together. Copy uses the clipboard, and puts back what was in it as well as it can: whoever uses the PC has to know that.
# forever: Delete Permanently, which is about the photo only, so with the keys in the list it deletes nothing and says so.
param([ValidateSet('delete','rename','advanced','copy','forever')][string]$Case='delete',[ValidateSet('folder','checked','viewed')][string]$In='folder',[string]$Only)
. "$PSScriptRoot\common.ps1"
Add-Type -AssemblyName System.Windows.Forms
$Only=@($Only -split ','|Where-Object{$_}); $c="$BF\c-cmd-$Case-$PID"; $sub=if($In -eq 'viewed'){'more\'}else{''}
& "$PSScriptRoot\corpus.ps1" -At "$BF\src-cmd-$PID" -Big 0|Out-Null; $from=@(Get-ChildItem "$BF\src-cmd-$PID\bf_a\pic*.png"|ForEach-Object FullName); $k=0
foreach($f in 'in\i1.png','in\i2.png',"${sub}a.png","${sub}b.png","${sub}c.png","${sub}p.png"){ $null=New-Item -ItemType Directory -Force (Split-Path "$c\$f"); [IO.File]::Copy($from[$k++%$from.Count],"$c\$f") }; Mark-Files $c
$o=@("== commands $Case, in: $In"); $checks=0; $bad=0
function Expect($what,$got,$want){ $script:checks++; $g="$($got -join ' ')"; $w="$($want -join ' ')"; if([string]::Equals($g,$w,'Ordinal')){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      got  $g`n      want $w" } }
function Disk { Changed $script:s0 (Snap $script:c) }
$same='gone: [] new: [] other content: []'
# How many files the viewer has, from "p.png (4/6)".
function In-Viewer { if([B]::Text($Main) -match '/([\d,]+)\)'){ $Matches[1] }else{ '?' } }
function Title { ([B]::Text($Main) -split ' ')[0] }
function Click-Row($name,$keys=0){ $i=[array]::IndexOf(@(Get-Rows),$name); if($i -lt 0){ $script:o+="   script: no row $name"; return }; $x,$y=RowPt $i; [B]::Click($List,$x,$y,$keys); Start-Sleep -Milliseconds 350 }
function Shut { foreach($n in 1..3){ if((Popup) -ne [IntPtr]::Zero){ [B]::Key((Popup),0x1B) }elseif((Field $List) -ne [IntPtr]::Zero){ [B]::Key((Field $List),0x1B) }elseif(Dialog){ [B]::Key((Dialog),0x1B) }else{ break }; Start-Sleep -Milliseconds 500 } }
# p is on screen, and these are selected. A folder is clicked in between, because that leaves the photo as it is.
function Set-Up([string[]]$what){ Shut; $null=Wait-Until {'p.png' -in @(Get-Rows)} 3000; Click-Row 'p.png'; $by='p.png'; if($In -ne 'checked'){ $by='in'; Click-Row 'in' }
 if($what[0] -ne 'in'){ foreach($n in $what){ Click-Row $n 8 }; Click-Row $by 8 }
 $got=@(); $i=[int][B]::Send($List,0x100C,-1,2); while($i -ge 0){ $got+=[B]::ItemText($List,$i,0); $i=[int][B]::Send($List,0x100C,$i,2) }; if("$got" -ne "$($what|Sort-Object)" -or (Title) -ne 'p.png'){ $script:o+="   script: selected '$got' instead of '$what', on screen $(Title)" } }
function Menu-Of($h,$x,$y,$item){ [B]::Post($h,0x204,2,[B]::XY($x,$y)); [B]::Post($h,0x205,0,[B]::XY($x,$y)); if(-not (Wait-Until {(Popup) -ne [IntPtr]::Zero} 2000)){ return 'no menu' }; Menu-Pick $item }
# The toolbar is drawn by Blaze itself: its trash button is this many points from the left, and from the top of the window's inside.
function Toolbar { $s=[B]::GetDpiForWindow($Main)/96; $p=New-Object B+RECT; [void][B]::GetWindowRect($Pane,[ref]$p); $at=[B]::Inside($Main); $x=[int](511*$s); $y=$p.T-$at[1]-[int](22*$s); [B]::Tap($Main,$x,$y); 'clicked' }
$item=@{delete='Delete*';rename='Rename*';advanced='Advanced Rename*';copy='Copy*';forever='Delete Permanently*'}[$Case]; $bar=@{delete='File>Delete';rename='File>Rename*';advanced='File>Advanced*';copy='Edit>Copy';forever='File>Delete Perm*'}[$Case]
$ways=[ordered]@{ key={ switch($Case){ 'delete'{[B]::Key($Main,0x2E)} 'rename'{[B]::Key($Main,0x71)} 'copy'{$null=[B]::CtrlKey($Main,$Main,0x43)} default{return 'no key'} }; 'pressed' }; 'menu bar'={ Cmd $bar }
 'row menu'={ if($Case -eq 'copy'){ return 'no such item' }; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$what[0])); $of=if($Case -eq 'delete'){ if($what.Count -gt 1){"Delete $($what.Count) Items"}else{'Delete'} }else{ $item }; Menu-Of $List $x $y $of }; toolbar={ if($Case -ne 'delete'){ return 'no button' }; Toolbar }; 'photo menu'={ Menu-Of $Main 1500 700 $item } }
function Outcome { switch($Case){
 'delete'{ Start-Sleep -Milliseconds 900; $q=''; if(Dialog){ $q=', after a question'; [B]::Key((Dialog),0x0D); Start-Sleep -Milliseconds 900 }; $script:note=$q; Disk }
 'forever'{ Start-Sleep -Milliseconds 600; Pic $Main "cmd-$PID-$n-$($what.Count)$($what[0])"; $q=if(Dialog){"a question '$([B]::Text((Dialog)))'; "}else{''}; Shut; "$q$(Disk)" }
 'rename'{ $null=Wait-Until {(Field $List) -ne [IntPtr]::Zero -or (Dialog)} 1500; Start-Sleep -Milliseconds 200; if((Field $List) -ne [IntPtr]::Zero){ "field '$([B]::Text((Field $List)))'" }elseif(Dialog){ "dialog '$([B]::Text((Dialog)))'" }else{ 'nothing' } }
 'advanced'{ $null=Wait-Until {Dialog} 1500; Start-Sleep -Milliseconds 300; if(Dialog){ Pic (Dialog) "cmd-$PID-$n-$($what.Count)$($what[0])"; "dialog '$([B]::Text((Dialog)))'" }else{ 'nothing' } }
 'copy'{ if(-not (Wait-Until {[B]::GetClipboardSequenceNumber() -ne $seq} 2000)){ return 'nothing new on the clipboard' }; Start-Sleep -Milliseconds 250; if($n -eq 'photo menu'){ return Whose-Picture }; (@(Clip {[Windows.Forms.Clipboard]::GetFileDropList()})|ForEach-Object{ if($_ -like "$c\*"){$_.Substring($c.Length+1).TrimEnd('\')}else{'something else'} }|Sort-Object) -join ' ' } } }
function Wanted([string[]]$w,$photo){ if($photo){ $w=@('p.png') }; $files=if($w[0] -eq 'in'){$w}else{$w|ForEach-Object{"$sub$_"}}; switch($Case){
 'delete'{ if($w[0] -eq 'in'){ $files='in\i1.png','in\i2.png' }; "gone: [$($files -join ', ')] new: [] other content: []" }
 'forever'{ $same }
 'rename'{ if($photo){"dialog 'Rename'"}elseif($w.Count -gt 1){"dialog 'Rename $($w.Count) Files'"}else{"field '$($w[0])'"} }
 'advanced'{ if($w[0] -eq 'in'){"dialog 'Rename 1 Item'"}else{"dialog 'Rename $($w.Count) File$(if($w.Count -gt 1){'s'})'"} }
 'copy'{ if($photo){'the picture of p.png'}else{ ($files|Sort-Object) -join ' ' } } } }
# Copy Image leaves the file out until somebody has chosen otherwise: it has the place and the camera in it. Each made-up picture has another colour.
function Whose-Picture { $i=Clip {[Windows.Forms.Clipboard]::GetImage()}; if(-not $i){ return 'no picture' }; $with=@(Clip {[Windows.Forms.Clipboard]::GetFileDropList()}).Count; $of='?'
 foreach($f in Get-ChildItem $c -Recurse -File){ $b=New-Object Drawing.Bitmap $f.FullName; $same=$b.Width -eq $i.Width -and $b.Height -eq $i.Height -and $b.GetPixel($b.Width/2,$b.Height/2).ToArgb() -eq $i.GetPixel($i.Width/2,$i.Height/2).ToArgb(); $b.Dispose(); if($same){ $of=$f.Name; break } }; "the picture of $of$(if($with){', with a file'})" }
# Another program may hold the clipboard for a moment, such as the one that shares it between a virtual machine and the computer it runs on.
function Clip([scriptblock]$do){ foreach($n in 1..30){ try{ return (& $do) }catch{ Start-Sleep -Milliseconds 100 } }; throw 'another program keeps the clipboard' }
# What's on the clipboard is kept in memory only, never shown or written anywhere. Some kinds can't be kept.
function Keep-Clipboard { $old=Clip {[Windows.Forms.Clipboard]::GetDataObject()}; $k=New-Object Windows.Forms.DataObject; $n=0; if($old){ foreach($f in $old.GetFormats($false)){ try{ $v=$old.GetData($f,$false); if($null -ne $v){ $k.SetData($f,$false,$v); $n++ } }catch{} } }; $p=Clip {[Windows.Forms.Clipboard]::GetImage()}; if($p){ $k.SetImage($p); $n++ }; if($n){ $k } }
if($Case -eq 'copy'){ $kept=Keep-Clipboard; $o+="   the clipboard had $(if($kept){"something, which comes back"}else{'nothing'})" }
try{ Start-Bf $c "cmd-$Case-$PID" 1800 1200; Start-Sleep 1; $s0=Snap $c; $sets=@(,@('in')+,@('b.png')+,@('a.png','c.png'))
 if($In -eq 'checked'){ $sets=$sets[1..2]; Click-Row 'a.png'; foreach($n in 'b.png','c.png','p.png'){ Click-Row $n 8 }; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'b.png')); $r=Menu-Of $List $x $y 'Check 4*'; Start-Sleep -Milliseconds 500; $t=@([B]::TreeItems($Tree)|Where-Object{$_.Name -like 'Checked*'})[0]; if(-not $t){ throw "no Checked in the sidebar ($r)" }; [B]::Click($Tree,$t.X,$t.Y); $null=Wait-Until {'in' -notin @(Get-Rows)} 4000 }
 if($In -eq 'viewed'){ $sets=$sets[1],$sets[2],$sets[0]; Go $c; $null=Wait-Until {'more' -in @(Get-Rows)} 4000; Start-Sleep -Milliseconds 500; Click-Row 'in'; Click-Row 'more' 8; [B]::Click((Ctl 7),20,10) }
 $null=Wait-Until {'p.png' -in @(Get-Rows)} 4000; Start-Sleep -Milliseconds 700; $r0=@(Get-Rows) -join ' '; Click-Row 'p.png'; $m0=In-Viewer; $o+="   listed: $r0; in the viewer: $m0"
 foreach($n in $ways.Keys){ if($Only -and $n -notin $Only){continue}; foreach($what in $sets){
  if($Case -eq 'advanced' -and $what.Count -gt 1 -and $n -ne 'photo menu'){ continue }   # several: Rename is the same dialog
  Set-Up $what; $seq=[B]::GetClipboardSequenceNumber(); $note=''; $did=& $ways[$n]; if("$did" -match '^(no |not in menu)'){ $o+="   ${n}: $("$did" -replace '^not in menu.*','no such item')"; Shut; break }
  $got=Outcome; for($t=1;$t -lt 4 -and $n -eq 'toolbar' -and $got -eq $same;$t++){ Set-Up $what; $null=& $ways[$n]; $got=Outcome; $note+=", a click got lost" }; $b0=$bad;   # see [B]::Tap
  Expect "${n}, selected: $($what -join ', ')$note" $got (Wanted $what ($n -eq 'photo menu')); if($bad -gt $b0){ Pic $Main "cmd-$PID-wrong-$bad" }; if($Case -eq 'delete' -and (Title) -ne 'p.png'){ $o+="      now on screen: $([B]::Text($Main))" }; Shut
  if($Case -eq 'delete' -and (Disk) -ne $same){ $null=Cmd 'Edit>Undo*'; if(-not (Wait-Until {(Disk) -eq $same} 4000)){ $bad++; $o+="   WRONG: Undo: $(Disk)"; break }; if(-not (Wait-Until {(@(Get-Rows) -join ' ') -eq $r0 -and (In-Viewer) -eq $m0} 3000)){ $bad++; $o+="   WRONG: after Undo, listed: $(@(Get-Rows) -join ' '); in the viewer: $(In-Viewer)"; Pic $Main "cmd-$PID-undo-$bad" } } } }
}catch{ $o+="   script: line $($_.InvocationInfo.ScriptLineNumber) $_" }finally{
 if($Case -eq 'copy'){ try{ if($kept){ Clip {[Windows.Forms.Clipboard]::SetDataObject($kept,$true,30,100)} }else{ Clip {[Windows.Forms.Clipboard]::Clear()} }; $o+='   the clipboard is as it was' }catch{ $o+="   THE CLIPBOARD IS NOT AS IT WAS: $_" } }
 $o; "$checks checks, $bad wrong"; Shut; "stop: $(Stop-Bf)"; Get-Content "$BF\cmd-$Case-$PID.err" -EA SilentlyContinue|Select-Object -Last 4 }
