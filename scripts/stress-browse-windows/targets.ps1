# Which files does a command take? (task #414) Each route in turn, by key, menu, context menu and button: what's asked, what's offered, and what changed on the disk.
# It judges nothing. It writes a line for each route, and brings back what went. Every file is made up and different.
#   -Case rename: twelve files checked in two folders, a thirteenth unchecked one on screen    eye: no row selected, but the eye in the list, with and without checks
#   all: 100 files in the viewer and 8 matches in the list, Ctrl+A in three places    trash: checked files here, elsewhere and filtered away, from menu, bar and strip
#   look: only the menus and pictures, to see where things are
param([ValidateSet('rename','eye','all','trash','look')][string]$Case='rename',[string]$Only='')
. "$PSScriptRoot\common.ps1"
$name="targets-$Case-$PID"; $c="$BF\c-$name"; $o=@("== targets $Case"); $n=0
function Photo($f,$i){ $null=New-Item -ItemType Directory -Force (Split-Path $f); $b=New-Object Drawing.Bitmap 600,400; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(40+($i*37)%200,40+($i*71)%200,40+($i*13)%200)); $q=New-Object Drawing.Font 'Segoe UI',90; $g.DrawString([IO.Path]::GetFileNameWithoutExtension($f),$q,[Drawing.Brushes]::White,40,110); $q.Dispose(); $g.Dispose(); $b.Save($f); $b.Dispose() }
if($Case -eq 'all'){ foreach($i in 1..100){ Photo "$c\hundred\$(if($i%12 -eq 5){'match'}else{'n'})$($i.ToString('000')).png" $i }; Photo "$c\two\b1.png" 201 }
else{ foreach($i in 1..6){ Photo "$c\one\a$i.png" $i; Photo "$c\two\b$i.png" (20+$i) }; foreach($i in 13..15){ Photo "$c\three\z$i.png" (40+$i) }; Photo "$c\three\zz.png" 60 }
$s0=Snap $c
function Say($s){ $script:o+="   $s" }
function Title { [B]::Text($Main) }
function To($folder,$first){ Go "$c\$folder"; if(-not (Wait-Until {$first -in @(Get-Rows)} 5000)){ throw "$folder isn't listed: $(@(Get-Rows) -join ' ')" }; Start-Sleep -Milliseconds 500 }
function Click-Row($f,$keys=0){ $i=[array]::IndexOf(@(Get-Rows),$f); if($i -lt 0){ throw "no row $f" }; $x,$y=RowPt $i; [B]::Click($List,$x,$y,$keys); Start-Sleep -Milliseconds 500 }
function Picked { $g=@(); $i=[int][B]::Send($List,0x100C,-1,2); while($i -ge 0 -and $g.Count -lt 200){ $g+=[B]::ItemText($List,$i,0); $i=[int][B]::Send($List,0x100C,$i,2) }; $g }
function Marked { [int][B]::Send($List,0x1032,0,0) }
function By-Photo { [B]::Click($Main,1500,1090); Start-Sleep -Milliseconds 700 }
function Items($menu,$like){ @([B]::BarItems($Main,$menu)|Where-Object{$_ -match $like}|ForEach-Object{ ($_ -split "`t")[0] }) }
# What the menus offer, and to whom.
function Offers { "File: $((Items 'File' 'Rename|Delete|Trash|Move .*Checked|Copy .*Checked') -join ' | ')"; "Edit: $((Items 'Edit' 'Check|Select|Undo') -join ' | ')" }
function Check-All-In($folder,$first){ To $folder $first; Click-Row $first; $null=[B]::Chord($Main,$Main,'C',0x41); Start-Sleep -Milliseconds 400; $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 600 }
function Hide-Browse($hide){ if([B]::IsWindowVisible($Pane) -eq $hide){ [B]::Post($Main,0x111,[B]::Bar($Main)['View>Browse'],0); Start-Sleep -Milliseconds 900; Find-Bf } }
# What came of it: a question, a window, a field in the list, files gone. Then everything is as before.
function Came($what,[int]$ms=1300){ Start-Sleep -Milliseconds $ms; $script:n++; $s=@(); $d=Dialog; $left=Changed $s0 (Snap $c); $plain='gone: [] new: [] other content: []'
 if($d){ Pic $d "$name-$n"; $s+="window '$([B]::Text($d))' (picture $n)"; [B]::Key($d,0x1B); if(-not (Wait-Until {-not (Dialog)} 2500)){ $s+='Esc does not close it' }; Start-Sleep -Milliseconds 400 }else{ Pic $Main "$name-$n" }
 $e=if([B]::IsWindowVisible($List)){ Field $List }else{ [IntPtr]::Zero }; if($e -ne [IntPtr]::Zero){ $s+="a field in the list with '$([B]::Text($e))'"; [B]::Key($e,0x1B); Start-Sleep -Milliseconds 500 }
 if($left -ne $plain){ $s+="on the disk $($left -replace ' new: \[\]| other content: \[\]')"; $u=[B]::Bar($Main); $k=$u.Keys|Where-Object{$_ -like 'Edit>Undo*'}|Select-Object -First 1; $s+="menu now '$k'"; if($k){ [B]::Post($Main,0x111,$u[$k],0); if(-not (Wait-Until {(Changed $script:s0 (Snap $script:c)) -eq $plain} 6000)){ $s+="NOT all back: $(Changed $s0 (Snap $c))" }; Start-Sleep -Milliseconds 700 } }
 if(-not $s.Count){ $s+="nothing (picture $n)" }; Say "$what -> $($s -join '; ')" }
function Menu($like){ $b=[B]::Bar($Main); $k=$b.Keys|Where-Object{$_ -like $like}|Select-Object -First 1; if(-not $k){ return "no '$like' in the menu" }; $m,$i=$k -split '>'; if("[grey] $i" -in @(Items $m '.')){ return "'$i' is gray" }; [B]::Post($Main,0x111,$b[$k],0); '' }
function By-Menu($what,$like){ $r=Menu $like; if($r){ Say "$what -> $r" }else{ Came $what } }
# A context menu: its words, then one of them.
function Context($where,$pick){ if($where -eq 'photo'){ $x,$y=1500,1090; $h=$Main }else{ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$where)); $h=$List }; [B]::Post($h,0x204,2,[B]::XY($x,$y)); [B]::Post($h,0x205,0,[B]::XY($x,$y))
 if(-not (Wait-Until {(Popup) -ne [IntPtr]::Zero} 2500)){ Say "right-click on ${where}: no menu"; return }; $l=@([B]::PopupItems((Popup))|ForEach-Object{ ($_ -split "`t")[0] }); Say "right-click on ${where}: $(($l|Where-Object{$_ -match 'Rename|Delete|Trash|Check'}) -join ' | ')"
 if(($l -like $pick).Count){ $r=Menu-Pick $pick; if($r -like 'picked*'){ Came "   there, $pick" }else{ Say "   there, ${pick}: $r"; [B]::Key($Main,0x1B) } }else{ [B]::Post((Popup),0x100,0x1B,0); Start-Sleep -Milliseconds 400; if((Popup) -ne [IntPtr]::Zero){ [B]::Post($Main,0x1F,0,0); Start-Sleep -Milliseconds 300 } } }
# A button that Blaze draws itself, by its place in a picture of the whole window (1800 x 1200, 200%). A click gets lost now and then, so up to three tries while nothing has come of it.
function Press($px,$py){ $x,$y=In-Picture $px $py; foreach($t in 1..3){ [B]::Tap($Main,$x,$y); Start-Sleep -Milliseconds 1100; if((Dialog) -or (Changed $s0 (Snap $c)) -ne 'gone: [] new: [] other content: []'){ return } } }
function Trash-Button { Press 1034 140 }
try{ Start-Bf $(if($Case -eq 'all'){"$c\hundred"}else{"$c\three"}) $name 1800 1200|ForEach-Object{ $o+=$_ }; Start-Sleep -Milliseconds 1200; Find-Bf
 switch($Case){
  'look'{ function Check($f){ Click-Row $f; $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 350 }; To 'two' 'b1.png'; Check 'b1.png'; To 'three' 'z13.png'; Check 'z13.png'; Check 'z14.png'; Click-Row 'z13.png'; By-Photo; $null=[B]::Chord($Main,$Main,'S',0x54); Start-Sleep -Milliseconds 1500; Pic $Main "$name-strip"; Say "with Browse: $(Title)"; Hide-Browse $true; By-Photo; Start-Sleep -Milliseconds 600; Pic $Main "$name-strip2" }
  'rename'{ Check-All-In 'one' 'a1.png'; Check-All-In 'two' 'b1.png'; To 'three' 'z13.png'; Click-Row 'z13.png'; $o+=" twelve checked in one and two; z13 in three on screen: $(Title)"
   foreach($w in 'Browse shown, keys in the list','Browse shown, keys by the photo','Browse hidden'){ $o+=" $w"; if($w -like '*list'){ Click-Row 'z13.png' }elseif($w -like '*photo'){ By-Photo }else{ Hide-Browse $true; By-Photo }; Offers|ForEach-Object{ Say $_ }
    [B]::Key($Main,0x71); Came 'F2'; if($w -like '*photo'){ By-Photo }; By-Menu 'File, Rename' 'File>Rename*'; if($w -like '*photo'){ By-Photo }; By-Menu 'File, Advanced Rename' 'File>Advanced*'; if($w -like '*photo'){ By-Photo }; Context 'photo' 'Rename*'; if($w -like '*list'){ Context 'z13.png' 'Rename*'; Context 'z14.png' 'Rename*' }
    if($w -like '*list'){ Click-Row 'z13.png' }elseif($w -like '*photo'){ By-Photo }; [B]::Key($Main,0x2E); Came 'Delete' 1800; if($w -like '*photo'){ By-Photo }; By-Menu 'File, Delete' 'File>Delete'; Trash-Button; Came 'the trash button above' 1800 } }
  'eye'{ foreach($k in 'nothing checked','twelve checked elsewhere'){ if($k -like 'twelve*'){ Check-All-In 'one' 'a1.png'; Check-All-In 'two' 'b1.png' }; To 'three' 'z13.png'
    $o+=" $k"; foreach($r in 'F2','Delete','Shift+Delete','Rename','Advanced','DeleteMenu','button','context'){ Click-Row 'z13.png'; Click-Row 'z13.png' 8; if($r -eq 'F2'){ Say "selected rows: $(Marked), on screen $(Title)"; Offers|ForEach-Object{ Say $_ }; Pic $Main "$name-$($k.Split(' ')[0])" }; if(Marked){ Say "script: still $(Marked) selected"; continue }
     switch($r){ 'F2'{ [B]::Key($Main,0x71); Came 'F2' } 'Delete'{ [B]::Key($Main,0x2E); Came 'Delete' 1800 } 'Shift+Delete'{ $null=[B]::Chord($Main,$Main,'S',0x2E); Came 'Shift+Delete' 1800 } 'Rename'{ By-Menu 'File, Rename' 'File>Rename*' } 'Advanced'{ By-Menu 'File, Advanced Rename' 'File>Advanced*' } 'DeleteMenu'{ By-Menu 'File, Delete' 'File>Delete' } 'button'{ Trash-Button; Came 'the trash button above' 1800 } 'context'{ Context 'z14.png' 'Rename*' } } } } }
  'all'{ foreach($k in 'the same folder is listed, filtered to 8','another folder is listed','no match'){ $o+=" 100 in the viewer, $k"; To 'hundred' 'n001.png'; Click-Row 'n001.png'; $f=Ctl 4
    if($k -like 'the same*'){ [B]::SetText($f,'match'); $null=Wait-Until {@(Get-Rows).Count -eq 8} 4000 }elseif($k -like 'no*'){ [B]::SetText($f,'nosuchthing'); $null=Wait-Until {@(Get-Rows).Count -eq 0} 4000 }else{ To 'two' 'b1.png' }; Start-Sleep -Milliseconds 700; Say "on screen $(Title), rows $(@(Get-Rows).Count)"
    foreach($w in 'the viewer','the list','the filter field'){ if($w -eq 'the viewer'){ By-Photo; $h=$Main }elseif($w -eq 'the list'){ if(@(Get-Rows).Count){ Click-Row (@(Get-Rows)[0]) }else{ [B]::Click($List,60,300) }; $h=$Main }else{ $h=Ctl 4; if($h -and [B]::IsWindowVisible($h)){ [B]::Click($h,20,8); Start-Sleep -Milliseconds 300 }else{ Say 'no filter field'; continue } }
     $before=@(Offers) -join '; '; if($w -like '*field'){ $null=[B]::CtrlKey($Main,$h,0x41) }else{ $null=[B]::Chord($Main,$h,'C',0x41) }; Start-Sleep -Milliseconds 1200; Say "Ctrl+A in ${w}: $(Marked) rows selected, $(Title)$(if($w -like '*field'){', selected in the field: '+('{0:X}' -f [B]::Send($h,0xB0,0,0))})"; Offers|ForEach-Object{ Say "   $_" }
     $script:n++; Pic $Main "$name-$n"; Say "   picture $n"; By-Photo; Say "   by the photo then: $((Items 'File' 'Checked') -join ' | '); $((Items 'Edit' 'Check') -join ' | ')"; $r=Menu 'Edit>Uncheck All*'; Start-Sleep -Milliseconds 700 }
    if($k -notlike 'another*'){ [B]::SetText((Ctl 4),''); Start-Sleep -Milliseconds 800 } } }
  'trash'{ $view=if([B]::Bar($Main).ContainsKey('View>Thumbnails')){'View>Thumbnails'}else{'View>*humbnail*'}
   function List-In-Pane { $r=New-Object B+RECT; [void][B]::GetWindowRect($List,[ref]$r); $q=New-Object B+RECT; [void][B]::GetWindowRect($Pane,[ref]$q); $s=[B]::GetDpiForWindow($Main)/96; [pscustomobject]@{L=($r.L-$q.L)/$s;R=($r.R-$q.L)/$s;B=($r.B-$q.T)/$s;S=$s} }
   function Bar-Trash { $r=List-In-Pane; if($r.R-$r.L -ge 440){ $x=$r.R-22-33; $y=$r.B+18 }else{ $x=$r.R-25; $y=$r.B+18+30 }; [B]::Click($Pane,[int]($x*$r.S),[int]($y*$r.S)) }
   foreach($k in 'two here','one elsewhere','one filtered away','two here, one elsewhere, one filtered away'){ if($Only -and $k -ne $Only){ continue }; foreach($route in 'menu','bar','strip'){ By-Photo; $null=Menu 'Edit>Uncheck All*'; Start-Sleep -Milliseconds 400
      if($k -match 'elsewhere'){ To 'two' 'b1.png'; Click-Row 'b1.png'; $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 400 }; To 'three' 'z13.png'; Click-Row 'z13.png'; if($k -match 'two here'){ $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 300; Click-Row 'z14.png'; $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 300 }
      if($k -match 'filtered'){ Click-Row 'zz.png'; $null=[B]::Chord($Main,$Main,'C',0x4B); Start-Sleep -Milliseconds 300; Click-Row 'z13.png'; [B]::SetText((Ctl 4),'z1'); [B]::SetText((Ctl 4),$(if($k -match 'two here'){'z1'}else{'z13'})); Start-Sleep -Milliseconds 700 }
      if($route -eq 'menu'){ By-Photo; if($k -ne $script:was){ $script:was=$k; $o+=" $k; on screen $(Title); rows $(@(Get-Rows) -join ' ')"; Offers|ForEach-Object{ Say $_ } }; $r=Menu 'File>Delete*Checked*'; if($r){ $r=Menu 'File>Move*Checked*Recycle Bin*' }; if($r){ Say "menu -> $r" }else{ Came 'menu, Delete Checked' 1800 } }
      elseif($route -eq 'bar'){ Bar-Trash; Came 'the bar under the list' 1800 }
      else{ By-Photo; $null=[B]::Chord($Main,$Main,'S',0x54); Start-Sleep -Milliseconds 1200; $script:n++; Pic $Main "$name-$n"; Say "the strip open: picture $n"; Press 1514 1092; Came 'the strip, Delete' 1800; $null=[B]::Chord($Main,$Main,'S',0x54); Start-Sleep -Milliseconds 700 }
      if($k -match 'filtered'){ [B]::SetText((Ctl 4),''); Start-Sleep -Milliseconds 600 } } } } }
}catch{ $o+="STOPPED: $($_.Exception.Message) ($(($_.ScriptStackTrace -split "`n")[0..1] -join ' < '))" }
finally{ if($P){ try{ By-Photo; $null=Menu 'Edit>Uncheck All*'; Start-Sleep -Milliseconds 500 }catch{}; Stop-Bf|ForEach-Object{ $o+=$_ } } }
$o+="at the end on the disk: $(Changed $s0 (Snap $c))"; $o|Set-Content "$BF\$name.txt"; $o; "pictures: $name-*"
