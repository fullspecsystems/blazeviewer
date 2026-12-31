# Move and Copy Checked Files Here (task #396): in the File menu, beside the rows and in the menu of a folder's row. The words must be right,
# the files must go where the words say, and Undo must bring files and checks back.
#   -Case bar: the bar at the foot of the list, with -Width points for the whole pane (its buttons are found by the layout in browse_native/mod.rs)
param([ValidateSet('here','named','grid','clash','gone','places','newfolder','bar')][string]$Case='here',[int]$Width=520,[switch]$NoCopy)   # -NoCopy: bar without Copy Here, whose Undo leaves four files in the Recycle Bin
$script:PaneWidth=$Width
. "$PSScriptRoot\common.ps1"
$c="$BF\c-put-$Case-$PID"; $o=@("== put-checked $Case"); $bad=0; $checks=0
& "$PSScriptRoot\corpus.ps1" -At "$BF\src-put-$PID" -Big 0|Out-Null; $from=@(Get-ChildItem "$BF\src-put-$PID\bf_a\pic*.png"|ForEach-Object FullName); $k=0
$long='A folder with a very long name that goes on and on'
foreach($f in 'one\a.png','one\b.png','one\same.png','two\c.png','two\same.png','best\d.png','best\same.png','best\in\e.png','Rock & Roll\f.png',"$long\g.png",'plain\h.png'){ $null=New-Item -ItemType Directory -Force (Split-Path "$c\$f"); [IO.File]::Copy($from[$k%$from.Count],"$c\$f"); $k++ }
Mark-Files $c
function Expect($what,$got,$want){ $script:checks++; $g="$($got -join ' | ')"; $w="$($want -join ' | ')"; if([string]::Equals($g,$w,'Ordinal')){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      got  $g`n      want $w" } }
# The two items of the File menu, as they are now.
function In-File { @([B]::BarItems($Main,'File')|Where-Object{$_ -match '(Move|Copy) .*Checked File' -and $_ -notmatch 'Checked To|Recycle Bin'}) }
function File-Says($what,$want){ $null=Wait-Until {("$(In-File)") -eq "$want"} 1500; Expect "File menu, $what" (In-File) $want }
function Two($n,$to){ $f=if($n -eq 1){'1 Checked File'}else{"$n Checked Files"}; "Move $f $to","Copy $f $to" }
$none='[grey] Move Checked Files Here','[grey] Copy Checked Files Here'
function Right-Click($x,$y){ [B]::Post($List,0x204,2,[B]::XY($x,$y)); [B]::Post($List,0x205,0,[B]::XY($x,$y)); Wait-Until {(Popup) -ne [IntPtr]::Zero} }
function Beside { $q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q); if(-not (Right-Click ($q.R-8) ($q.B-8))){ $script:o+='   NO MENU beside the rows' } }
function On-Row($name){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$name)); if(-not (Right-Click $x $y)){ $script:o+="   NO MENU on $name" } }
function Of-Popup { @([B]::PopupItems((Popup))|Where-Object{$_ -match '(Move|Copy) .*Checked File'}) }
function Close-Popup { [B]::Key((Popup),0x1B); $null=Wait-Until {(Popup) -eq [IntPtr]::Zero} }
function Click-Row($name,$keys=0){ $i=[array]::IndexOf(@(Get-Rows),$name); if($i -lt 0){ $script:o+="   script: no row $name"; return }; $x,$y=RowPt $i; [B]::Click($List,$x,$y,$keys); Start-Sleep -Milliseconds 400 }
function Check-Row($name){ On-Row $name; $r=Menu-Pick 'Check*'; Start-Sleep -Milliseconds 250; if($r -notlike 'picked*'){ $script:o+="   script: check ${name}: $r" } }
function To($folder,$first){ Go "$c\$folder"; if(-not (Wait-Until {$first -in @(Get-Rows)} 4000)){ $script:o+="   script: $folder isn't listed: $(@(Get-Rows) -join ', ')" }; Start-Sleep -Milliseconds 500 }
# $c by its scope: inside Wait-Until, $c is its own parameter.
function Files-Are($what,$want){ $null=Wait-Until {(Changed $script:s0 (Snap $script:c)) -eq $want} 5000; Expect $what (Changed $script:s0 (Snap $script:c)) $want }
function Undo-It { $u=Cmd 'Edit>Undo*'; $script:o+="   $u" }
$same='gone: [] new: [] other content: []'; $script:s0=Snap $c
try{ Start-Bf "$c\one" "put-$Case-$PID" 2100 1300; Start-Sleep 1
 File-Says 'nothing checked' $none
 Check-Row 'a.png'; Check-Row 'same.png'
 File-Says 'both are in here already' $none
 To 'two' 'c.png'; Check-Row 'c.png'; Check-Row 'same.png'
 File-Says 'two of four are elsewhere' (Two 2 'Here')
 switch($Case){
 'here'{
  To 'best' 'd.png'; File-Says 'in best' (Two 4 'Here')
  Beside; Expect 'beside the rows' (Of-Popup) (Two 4 'Here'); Pic (Popup) "put-beside-$PID"; $o+="   $(Menu-Pick 'Copy 4*')"
  Files-Are 'copied from beside the rows' 'gone: [] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png] other content: []'
  File-Says 'after copying they are still checked' (Two 4 'Here'); Pic $Main "put-copied-$PID"
  Undo-It; Files-Are 'Undo after copying' $same; File-Says 'after Undo, too' (Two 4 'Here')
  $o+="   $(Cmd 'File>Move 4 Checked Files Here')"
  Files-Are 'moved from the File menu' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png] other content: []'
  $o+="   listed: $(@(Get-Rows) -join ', ')"; File-Says 'after moving' $none
  Undo-It; Files-Are 'Undo after moving' $same; File-Says 'after Undo, too' (Two 4 'Here')
  Beside; $o+="   $(Menu-Pick 'Move 4*')"
  Files-Are 'moved from beside the rows' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png] other content: []'
  Undo-It; Files-Are 'Undo' $same
  $o+="   $(Cmd 'File>Copy 4 Checked Files Here')"
  Files-Are 'copied from the File menu' 'gone: [] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png] other content: []'
  Undo-It; Files-Are 'Undo' $same }
 'named'{
  To 'best' 'd.png'; Click-Row 'in'; File-Says 'folder in is selected' (Two 4 "to $([char]0x201C)in$([char]0x201D)")
  $o+="   $(Cmd 'File>Move 4*')"; Files-Are 'into the selected folder' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [best\in\a.png, best\in\c.png, best\in\same-1.png, best\in\same.png] other content: []'
  Undo-It; Files-Are 'Undo' $same
  Click-Row 'in'; File-Says 'in is selected again' (Two 4 "to $([char]0x201C)in$([char]0x201D)")
  Beside; Expect 'beside the rows while in was selected' (Of-Popup) (Two 4 'Here'); Close-Popup; File-Says 'after that' (Two 4 'Here')
  Go $c; $null=Wait-Until {'plain' -in @(Get-Rows)} 4000; Start-Sleep -Milliseconds 500
  On-Row 'Rock & Roll'; Expect 'menu of Rock & Roll (as written into the menu)' (Of-Popup) (Two 4 "to $([char]0x201C)Rock && Roll$([char]0x201D)"); Pic (Popup) "put-amp-$PID"; Close-Popup
  Click-Row 'Rock & Roll'; File-Says 'Rock & Roll is selected (as written into the menu)' (Two 4 "to $([char]0x201C)Rock && Roll$([char]0x201D)")
  On-Row $long; $o+="   long: $((Of-Popup)[0])"; Close-Popup
  Click-Row 'plain'; Click-Row 'one' 8; File-Says 'two folders are selected' (Two 4 'Here')
  On-Row 'plain'; Expect 'menu of plain, one of two that are selected' (Of-Popup) (Two 4 "to $([char]0x201C)plain$([char]0x201D)"); $o+="   whole menu: $([B]::PopupItems((Popup)) -join ' | ')"; Close-Popup
  Click-Row 'plain'; On-Row 'one'; Expect 'menu of one, while plain is selected: two are in one already' (Of-Popup) (Two 2 "to $([char]0x201C)one$([char]0x201D)"); $o+="   $(Menu-Pick 'Copy 2*')"
  Files-Are 'into one, not into plain' 'gone: [] new: [one\c.png, one\same-1.png] other content: []'; File-Says 'one is selected now, and what is left is in there' $none
  Undo-It; Files-Are 'Undo' $same }
 'grid'{
  To 'best' 'd.png'; Beside; $o+="   $(Menu-Pick '*Medium icons*')"; Start-Sleep 1
  File-Says 'as a grid' (Two 4 'Here'); Click-Row 'in'; File-Says 'folder in is selected in the grid' (Two 4 "to $([char]0x201C)in$([char]0x201D)")
  On-Row 'in'; Expect 'its menu' (Of-Popup) (Two 4 "to $([char]0x201C)in$([char]0x201D)"); Close-Popup
  Beside; Expect 'beside the pictures' (Of-Popup) (Two 4 'Here'); $o+="   $(Menu-Pick 'Move 4*')"
  Files-Are 'moved beside the pictures' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png] other content: []'; Pic $Main "put-grid-$PID"
  Undo-It; Files-Are 'Undo' $same; File-Says 'and the checks' (Two 4 'Here') }
 'clash'{   # moved, moved on, and both taken back; then a name that's taken again before Undo
  To 'best' 'd.png'; $null=Cmd 'File>Move 4*'; Files-Are 'moved' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png] other content: []'
  Check-Row 'same-1.png'; Check-Row 'same.png'; To 'plain' 'h.png'; File-Says 'two from best' (Two 2 'Here'); $null=Cmd 'File>Copy 2*'
  Files-Are 'copied on' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [best\a.png, best\c.png, best\same-1.png, best\same-2.png, plain\same-1.png, plain\same.png] other content: []'
  Undo-It; Undo-It; Files-Are 'Undo twice' $same; File-Says 'the four and best\same.png are checked again' (Two 5 'Here')
  $null=Cmd 'File>Move 5*'; Files-Are 'moved into plain' 'gone: [best\same.png, one\a.png, one\same.png, two\c.png, two\same.png] new: [plain\a.png, plain\c.png, plain\same-1.png, plain\same-2.png, plain\same.png] other content: []'
  [IO.File]::WriteAllText("$c\one\a.png",'somebody else made this'); Undo-It
  $o+="   Undo while one\a.png is there again: $(Changed $script:s0 (Snap $c))"; $o+="   one\a.png is $(if([IO.File]::ReadAllText("$c\one\a.png") -eq 'somebody else made this'){'still the other program''s'}else{'REPLACED'})"; Pic $Main "put-clash-$PID"; $o+="   File menu: $(In-File)" }
 'gone'{   # a checked file is deleted by another program, then the listed folder is
  To 'best' 'd.png'; [IO.File]::Delete("$c\one\a.png"); [IO.File]::Move("$c\two\c.png","$c\two\c2.png"); Start-Sleep 3; $o+="   one checked file deleted, one renamed outside: $(In-File)"
  $o+="   $(Cmd 'File>Move 4*')"; Start-Sleep 1; Pic $Main "put-gone-$PID"; $o+="   $(Changed $script:s0 (Snap $c))"; $o+="   File menu after: $(In-File)"
  Undo-It; $o+="   $(Changed $script:s0 (Snap $c))"; $o+="   File menu after Undo: $(In-File)"
  To 'plain' 'h.png'; Remove-Item -Recurse "$c\plain"; Start-Sleep 3; Pic $Main "put-gone2-$PID"; $o+="   the listed folder is gone, rows: $(@(Get-Rows) -join ', '); File menu: $(In-File)"; Beside; $o+="   beside: $(Of-Popup)"; Close-Popup }
 'places'{   # places that aren't a folder
  Go $c; $null=Wait-Until {'plain' -in @(Get-Rows)} 4000; Start-Sleep -Milliseconds 400; Click-Row 'best'; Click-Row 'plain' 8; [B]::Click((Ctl 7),20,10); Start-Sleep 2; $o+="   viewed together: $(@(Get-Rows) -join ', ')"
  File-Says 'best and plain viewed together, nothing selected' $none; Beside; Expect 'beside' (Of-Popup) $none; Expect 'New folder is grey in there' (@([B]::PopupItems((Popup))|Where-Object{$_ -like '*New folder*'})) '[grey] New folder'; $o+="   whole menu: $([B]::PopupItems((Popup)) -join ' | ')"; Close-Popup
  Click-Row 'plain'; File-Says 'plain selected in there' (Two 4 "to $([char]0x201C)plain$([char]0x201D)"); $null=Cmd 'File>Copy 4*'
  Files-Are 'copied into plain' 'gone: [] new: [plain\a.png, plain\c.png, plain\same-1.png, plain\same.png] other content: []'; Start-Sleep -Milliseconds 700; $o+="   listed: $(@(Get-Rows) -join ', ')"; Pic $Main "put-together-$PID"
  Click-Row 'c.png'; Start-Sleep 1; $o+="   a click on c.png, which was just copied there: $(@(Get-Rows) -join ', '); title '$([B]::Text($Main))'"; Pic $Main "put-clicked-$PID"
  Undo-It; Files-Are 'Undo' $same; Start-Sleep -Milliseconds 700; $o+="   listed: $(@(Get-Rows) -join ', ')"
  $t=@([B]::TreeItems($Tree)|Where-Object{$_.Name -like 'Checked*'})[0]; if($t){ [B]::Click($Tree,$t.X,$t.Y); Start-Sleep 1; $o+="   Checked: $(@(Get-Rows) -join ', ')"; File-Says 'in Checked' $none; Beside; Expect 'beside, in Checked' (Of-Popup) $none; Close-Popup; Pic $Main "put-checked-$PID" }else{ $o+='   script: no Checked row' } }
 'bar'{   # Without Move and Copy ($noput) the bar has one line at any width.
  function List-In-Pane { $a=New-Object B+RECT; [void][B]::GetWindowRect($List,[ref]$a); $b=New-Object B+RECT; [void][B]::GetWindowRect($Pane,[ref]$b); $s=[B]::GetDpiForWindow($Main)/96; @{L=($a.L-$b.L)/$s;R=($a.R-$b.L)/$s;B=($a.B-$b.T)/$s;H=($a.B-$a.T)/$s;S=$s} }
  function Press-Bar($what){ $r=List-In-Pane; $w=$r.R-$r.L; $one=$w -ge 440 -or $script:noput; $y1=$r.B+18; $y2=$y1+30; $x=$r.R-22; $tr=if($one){ @(($x-33),$y1) }else{ @(($r.R-25),$y2) }; $e=($r.R-40-6-($r.L+10)-6)/2
   $at=switch($what){ 'x'{ @($x,$y1) } 'trash'{ $tr } 'copy'{ if($one){ @(($tr[0]-60),$y1) }else{ @(($r.L+16+1.5*$e),$y2) } } 'move'{ if($one){ @(($tr[0]-155),$y1) }else{ @(($r.L+10+$e/2),$y2) } } }
   [B]::Click($Pane,[int]($at[0]*$r.S),[int]($at[1]*$r.S)); Start-Sleep -Milliseconds 700 }
  function Bar-There { (List-In-Pane).H -lt $script:h0-20 }
  function Bar-Is($what,$want){ $null=Wait-Until {(Bar-There) -eq $want} 2000; Expect "the bar, $what" $(if(Bar-There){'there'}else{'not there'}) $(if($want){'there'}else{'not there'}) }
  $four='best\a.png, best\c.png, best\same-1.png, best\same-2.png'; $theirs='one\a.png, one\same.png, two\c.png, two\same.png'; $r=List-In-Pane; $script:h0=$r.H; $o+="   the list is $([int]($r.R-$r.L)) points wide and $([int]$r.H) high with the bar"
  Pic $Main "bar-$PID-two"; Press-Bar 'x'; $script:h0=(List-In-Pane).H; $o+="   without the bar $([int]$script:h0) high"; File-Says 'after the x' $none; Files-Are 'the x changes no file' $same
  To 'one' 'a.png'; Check-Row 'a.png'; Bar-Is 'one file checked' $true; Check-Row 'same.png'; Pic $Main "bar-$PID-allhere"; Press-Bar 'move'; Files-Are 'Move Here, with all of them in here' $same; Press-Bar 'copy'; Files-Are 'Copy Here, with all of them in here' $same
  To 'two' 'c.png'; Check-Row 'c.png'; Check-Row 'same.png'; To 'best' 'd.png'; File-Says 'in best' (Two 4 'Here'); Pic $Main "bar-$PID-best"
  if(-not $NoCopy){ Press-Bar 'copy'; Files-Are 'Copy Here' "gone: [] new: [$four] other content: []"; File-Says 'after the copy they are still checked' (Two 4 'Here'); Bar-Is 'after the copy' $true; Undo-It; Files-Are 'Undo' $same }
  Press-Bar 'move'; Files-Are 'Move Here' "gone: [$theirs] new: [$four] other content: []"; Bar-Is 'after the move' $false; Undo-It; Files-Are 'Undo' $same; Bar-Is 'after Undo' $true
  Click-Row 'in'; Press-Bar 'move'; Files-Are 'Move Here with the folder in selected' "gone: [$theirs] new: [$four] other content: []"; Undo-It; Files-Are 'Undo' $same; Click-Row 'd.png'
  Press-Bar 'trash'; $q=[bool](Dialog); Expect 'the trash asks for four' $q $true; if($q){ Pic (Dialog) "bar-$PID-question"; [B]::Key((Dialog),0x1B); Start-Sleep -Milliseconds 700 }; Files-Are 'no' $same; File-Says 'they are still checked' (Two 4 'Here')
  Press-Bar 'trash'; if(Dialog){ [B]::Key((Dialog),0x0D) }; Files-Are 'yes' "gone: [$theirs] new: [] other content: []"; Bar-Is 'after the trash' $false; $t0=[Environment]::TickCount64; $was=@([B]::BarItems($Main,'Edit'))[0]; $ok=Wait-Until {@([B]::BarItems($Main,'Edit'))[0] -like 'Undo Delete 4*'} 5000; $o+="   once the files were gone Edit said '$was', and $([Environment]::TickCount64-$t0) ms later '$(@([B]::BarItems($Main,'Edit'))[0])'"; Undo-It; Files-Are 'Undo' $same; $o+="   checked after Undo: $(In-File)"
  Open-Checked; $o+="   in Checked: $(@(Get-Rows) -join ', ')"; Pic $Main "bar-$PID-checked"; Press-Bar 'move'; $script:noput=$true; Press-Bar 'move'; Files-Are 'where Move Here would be, in Checked' $same; Press-Bar 'trash'; Expect 'the trash asks in Checked' ([bool](Dialog)) $true; if(Dialog){ [B]::Key((Dialog),0x1B); Start-Sleep -Milliseconds 600 }; Files-Are 'no' $same; $script:noput=$false
  To 'best' 'd.png'; Press-Bar 'x'; Bar-Is 'after the x' $false; Click-Row 'd.png'; Check-Row 'd.png'; Press-Bar 'trash'; Expect 'the trash asks for one' ([bool](Dialog)) $false; if(Dialog){ [B]::Key((Dialog),0x1B) }; Files-Are 'one file to the bin' 'gone: [best\d.png] new: [] other content: []'; Undo-It; Files-Are 'Undo' $same }
 'newfolder'{
  To 'plain' 'h.png'; Beside; $o+="   $(Menu-Pick 'New folder')"; if(-not (Wait-Until {(Field $List) -ne [IntPtr]::Zero} 3000)){ $o+='   NO FIELD' }; $o+="   while the name is open: $(In-File)"
  $f=Field $List; [B]::SetText($f,'Fresh & new'); $null=[B]::Send($f,0xB1,11,11); [B]::Key($f,0x0D); $null=Wait-Until {'Fresh & new' -in @(Get-Rows)}; Start-Sleep -Milliseconds 500
  File-Says 'the new folder' (Two 4 "to $([char]0x201C)Fresh && new$([char]0x201D)"); $null=Cmd 'File>Move 4*'
  Files-Are 'moved into it' 'gone: [one\a.png, one\same.png, two\c.png, two\same.png] new: [plain\Fresh & new\a.png, plain\Fresh & new\c.png, plain\Fresh & new\same-1.png, plain\Fresh & new\same.png] other content: []'; Pic $Main "put-new-$PID"
  Undo-It; Files-Are 'Undo' $same; $o+="   rows: $(@(Get-Rows) -join ', ')" } }
# With five checked files or more, Blaze asks before it closes.
}finally{ $o; "$checks checks, $bad wrong"; if((Popup) -ne [IntPtr]::Zero){[B]::Key((Popup),0x1B)}; $null=Cmd 'Edit>Uncheck All*'; "stop: $(Stop-Bf)"; Get-Content "$BF\put-$Case-$PID.err"|Select-Object -Last 10; "pictures: *-$PID.png" }
