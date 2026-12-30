# Files that other programs add, delete and rename in the listed folder, while something else is going on in Browse.
param([ValidateSet('shows','hidden','naming','newfolder','address','menu','select','folder','grow','twins','camera','return','scrollbar','confirm','shrink','waiting','gapkeys','gapends')][string]$Case,[int]$Seed=1,[int]$Presses=160,[string]$Extra='',[int]$Grow=40,[string]$Name='grow.png',[int]$Above=0,[double[]]$Stall=(0,0),[switch]$Control,[int]$Pace=20,[string]$Ways='',[switch]$Type,[switch]$Front)
. "$PSScriptRoot\common.ps1"
$c="$BF\c-watch-$Case-$PID"; & "$PSScriptRoot\corpus.ps1" -At $c -Big 0|Out-Null; Mark-Files $c
$d="$c\bf_a"; $o=@("== $Case")

function Add-File($name){ [IO.File]::Copy("$c\bf_b\b1.png","$d\$name") }
function Rows-Now { @(Get-Rows) }
# How long until the list says so, in ms.
function Until([scriptblock]$is,[int]$most=6000){ $t=[Environment]::TickCount64; if(Wait-Until $is $most){"after $([Environment]::TickCount64-$t) ms"}else{"NOT within $most ms"} }
# Several windows at once: all are open before one begins, and none closes before all are done, because both take the keyboard.
function Begin-Together { if($env:BF_SYNC){ while([DateTimeOffset]::Now.ToUnixTimeMilliseconds() -lt [long]$env:BF_SYNC){Start-Sleep -Milliseconds 20} } }
function End-Together([int]$after){ if($env:BF_SYNC){ while([DateTimeOffset]::Now.ToUnixTimeMilliseconds() -lt [long]$env:BF_SYNC+1000*$after){Start-Sleep -Milliseconds 50} } }
# Text put into a field, and the caret at its end as after typing: Blaze looks at the field after each key and caret move, not when a program sets the text.
function Put($f,$text){ [B]::SetText($f,$text); $null=[B]::Send($f,0xB1,$text.Length,$text.Length) }
# Rename with F2 and no menu, which would take the keyboard from the other windows.
function Rename-Key([int]$row){ if($row -lt 0){return $false}; $null=[B]::Send($List,0x1013,$row,0); Start-Sleep -Milliseconds 250; $x,$y=RowPt $row; [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 350; [B]::Key($Main,0x71); [bool](Wait-Until {(Field $List) -ne [IntPtr]::Zero} 2000) }
# The name on the row that the field covers.
function Field-On { $f=Field $List; if($f -eq [IntPtr]::Zero){return 'none'}; $a=New-Object B+RECT;$b=New-Object B+RECT;[void][B]::GetWindowRect($f,[ref]$a);[void][B]::GetWindowRect($List,[ref]$b); $y=($a.T+$a.B)/2-$b.T
 $n=[B]::Send($List,0x1004,0,0); for($i=0;$i -lt $n;$i++){ $r=[B]::ItemRect($List,$i,0); if($y -ge $r.T -and $y -lt $r.B){return "row $i, $([B]::ItemText($List,$i,0))"} }; 'no row' }
function Say-Field { $f=Field $List; if($f -ne [IntPtr]::Zero){$q=[B]::Send($f,0xB0,0,0); "field '$([B]::Text($f))', selected $($q -band 0xFFFF) to $($q -shr 16)"}else{'FIELD CLOSED'} }
function Row-Menu($name){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$name)); [B]::Post($List,0x204,2,[B]::XY($x,$y)); [B]::Post($List,0x205,0,[B]::XY($x,$y)); Wait-Until {(Popup) -ne [IntPtr]::Zero} }
# Blaze in front, as it is for a person. Windows allows it only after nobody has touched the PC for a while; otherwise it stays behind, and the output says so.
function To-Front { if(-not ('W.F' -as [type])){ Add-Type -Name F -Namespace W -MemberDefinition '[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);[DllImport("user32.dll")]public static extern bool ShowWindow(IntPtr h,int c);[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);' }
 $h=[B]::GetForegroundWindow(); [uint32]$q=0; $null=[W.F]::GetWindowThreadProcessId($h,[ref]$q); $whose=if($h -eq [IntPtr]::Zero){'nobody'}else{(Get-Process -Id $q).Name}; $null=[W.F]::SetForegroundWindow($Main); $way='asked'
 if(-not (Wait-Until {[B]::GetForegroundWindow() -eq $Main} 800)){ $null=[W.F]::ShowWindow($Main,6); Start-Sleep -Milliseconds 500; $null=[W.F]::ShowWindow($Main,9); Start-Sleep -Milliseconds 500; $null=[W.F]::SetForegroundWindow($Main); $way='minimized and restored' }
 $script:o+="Blaze in front: $(Wait-Until {[B]::GetForegroundWindow() -eq $Main} 1500) ($way; before it: $whose)" }
function Selected { $i=-1; $all=@(); while($true){ $i=[int][B]::Send($List,0x100C,$i,2); if($i -lt 0 -or $all.Count -gt 9){break}; $all+=[B]::ItemText($List,$i,0) }; $all -join ', ' }

if($Above){ 1..$Above|ForEach-Object{ Add-File ('m{0:000}.png' -f $_) } }; $prof="watch-$Case-$PID"; if($Case -eq 'grow'){ $null=New-Item -ItemType Directory -Force "$BF\prof-$prof\BlazeViewer"; Set-Content "$BF\prof-$prof\BlazeViewer\settings.toml" 'browse_sidebar = false' }   # room for the Size column
if($Case -eq 'twins'){ $null=New-Item -ItemType Directory "$d\in"; [IO.File]::Copy("$d\pic09.png","$d\in\pic05.png") }
try{ Start-Bf $d $prof 2100 1300; Start-Sleep 1; if($Front){ To-Front }
 switch($Case){
 'shows'{
  Add-File 'aaa.png'; $o+="added: $(Until {'aaa.png' -in (Rows-Now)})"
  [IO.File]::Move("$d\aaa.png","$d\zzz.png"); $o+="renamed: $(Until {'zzz.png' -in (Rows-Now) -and 'aaa.png' -notin (Rows-Now)})"
  [IO.File]::Delete("$d\zzz.png"); $o+="deleted: $(Until {'zzz.png' -notin (Rows-Now)})"
  1..200|ForEach-Object{ [IO.File]::Copy("$d\pic01.png","$d\many$_.png") }; $o+="200 at once: $(Until {[B]::Send($List,0x1004,0,0) -eq 215} 9000)" }
 'hidden'{   # Browse closed, and the watcher asleep, then open again
  foreach($round in 1,2){
   $null=Cmd 'View>Browse'; $o+="closed: $(-not [B]::IsWindowVisible($Pane))"; Add-File "while-closed$round.png"; Start-Sleep 3
   $null=Cmd 'View>Browse'; Find-Bf; $o+="open: $([B]::IsWindowVisible($Pane)); added while it was closed: $(Until {"while-closed$round.png" -in (Rows-Now)})"
   Add-File "after$round.png"; $o+="added after that: $(Until {"after$round.png" -in (Rows-Now)})" } }
 'naming'{   # a name half typed while a file comes in below it, then above it, and then while the file itself is deleted
  foreach($new in 'zz-below.png','aa-above.png',''){
   $o+="rename pic05: $(Start-Rename 'pic05.png')"; [B]::SetText((Field $List),'half typed.png'); $null=[B]::Send((Field $List),0xB1,2,4); $s=Snap $c
   if($new){ Add-File $new; $o+="   $new listed $(Until {$new -in (Rows-Now)}); $(Say-Field)" }else{ [IO.File]::Delete("$d\pic05.png"); $o+="   pic05.png deleted, gone from the list $(Until {'pic05.png' -notin (Rows-Now)}); $(Say-Field)" }
   Start-Sleep 3; $o+="   3 s later: $(Say-Field)"; if($new -like 'aa*'){ Pic $Main 'watch-naming' }
   $f=Field $List; [B]::Key($(if($f -ne [IntPtr]::Zero){$f}else{$List}),0x0D); Start-Sleep 1; $o+="   after Return: $(Changed $s (Snap $c)); $(Say-Field)"
   if(Test-Path "$d\half typed.png"){ [IO.File]::Move("$d\half typed.png","$d\pic05.png"); $null=Until {'pic05.png' -in (Rows-Now)} } } }
 'twins'{   # a folder opened in the list holds a file with the same name as the one being renamed: the name must never go to that one
  $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'in')); [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 600; [B]::Key($Main,0x27); $o+="two rows named pic05.png: $(Wait-Until {@(Get-Rows|Where-Object{$_ -eq 'pic05.png'}).Count -eq 2})"; Begin-Together
  $good=0; $wrong=0; foreach($k in 1..6){ $gone=$k%2 -eq 0; $what=if($gone){'deleted'}else{'eight files above'}; if(-not (Rename-Key ([array]::LastIndexOf(@(Get-Rows),'pic05.png')))){$o+="   ${k}: no field"; continue}
   Put (Field $List) "half$k.png"; if(-not $gone){ 1..8|ForEach-Object{ Add-File "a$k$_.png" } }; $s=Snap $c; if($gone){ [IO.File]::Delete("$d\pic05.png") }; Start-Sleep 3; $on="$(Say-Field) on $(Field-On)"; if((Test-Path "$d\half$k.png") -or (Test-Path "$d\in\half$k.png")){$o+="   ${what}: NAMED WITHOUT RETURN. $on"}
   $f=Field $List; if($f -ne [IntPtr]::Zero){ if($on -notlike '*, pic05.png'){[B]::Post($f,0x102,120,1); Start-Sleep -Milliseconds 150}; [B]::Key($f,0x0D); Start-Sleep -Milliseconds 800 }; $now=Snap $c
   $lost=@($s.Keys|Where-Object{-not $now.ContainsKey($_) -and $_ -ne 'bf_a\pic05.png'}); $right=if($gone){-not $now.ContainsKey("bf_a\half$k.png")}else{$now["bf_a\half$k.png"] -eq $s['bf_a\pic05.png']}
   if($lost){$wrong++; $o+="   ${what}: WRONG FILE. $on; gone: $($lost -join ', ')"}elseif($right){$good++}else{$o+="   ${what}: not renamed. $on"}
   $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B); Start-Sleep -Milliseconds 300}
   if(Test-Path "$d\half$k.png"){[IO.File]::Delete("$d\half$k.png")}; if(Test-Path "$d\in\half$k.png"){[IO.File]::Move("$d\in\half$k.png","$d\in\pic05.png")}; if(-not (Test-Path "$d\pic05.png")){[IO.File]::Copy("$d\pic10.png","$d\pic05.png")}; Get-ChildItem $d -File|Where-Object{$_.Name -like "a$k*" -or $_.Name -like 'x*'}|ForEach-Object{$_.Delete()}
   $null=Wait-Until {$r=@(Get-Rows); @($r|Where-Object{$_ -eq 'pic05.png'}).Count -eq 2 -and "half$k.png" -notin $r} 5000 }
  $o+="   right: $good, WRONG: $wrong, of 6"; End-Together 48 }
 'camera'{   # a name typed letter by letter while files keep coming in above it. -Control: the same without the files
  Begin-Together
  $o+="rename pic05: $(Rename-Key ([array]::IndexOf(@(Get-Rows),'pic05.png')))"; Put (Field $List) ''; $s=Snap $c; $want=('typed while a camera fills the folder '*$(if($Pace -gt 90){1}else{4}))+'.png'; $again=0; $was=''; $odd=$false
  if(-not $Control){ $job=Start-ThreadJob -ArgumentList $d { param($d) 1..60|ForEach-Object{ [IO.File]::Copy("$d\pic01.png","$d\ab{0:00}.png" -f $_); Start-Sleep -Milliseconds 230 } } }
  # Each letter goes to whatever has the keyboard, as real typing does, and the text must then be what was typed so far.
  $i=0; $astray=@{}; while($i -lt $want.Length){ $to=[B]::Focus($Main); $what=if($to -eq [IntPtr]::Zero){'nothing'}else{[B]::Cls($to)}; $so=$want.Substring(0,$i+1)
   if($what -eq 'Edit' -or $what -eq 'SysListView32'){ [B]::Post($to,0x102,[int]$want[$i],1) }; Start-Sleep -Milliseconds (Get-Random -Minimum $Pace -Maximum ($Pace+110))
   $ok=Wait-Until {[B]::Text((Field $List)) -ceq $so} 700; $on=Field-On; $t1=[B]::Text((Field $List)); if($on -ne $was){$o+="   letter ${i}: field on $on, '$t1'"; $was=$on}
   if($ok){$i++}elseif($t1 -ceq $want.Substring(0,$i)){ if($what -eq 'Edit' -and -not [B]::IsWindow($to)){$again++}else{$astray[$what]++; $o+="   letter ${i}: LOST, the keyboard was at $what"}; if(($astray.Values|Measure-Object -Sum).Sum -gt 8){$odd=$true;break} }else{$o+="   letter ${i}: '$so' expected, became '$t1' on $on"; Pic $Main "watch-camera-$PID"; $odd=$true; break} }
  if($Front){$o+="   still in front at the end: $([B]::GetForegroundWindow() -eq $Main)"}; $o+="   letters lost because the keyboard was elsewhere: $(if($astray.Count){@($astray.GetEnumerator()|ForEach-Object{"$($_.Value) at $($_.Key)"}) -join ', '}else{0})"
  $o+="   named without Return: $([bool](Get-ChildItem $d -Filter 'typed*'))"
  $o+="   $again letters fell on the old field, which is the script's doing, and were sent again; $(Say-Field), on $(Field-On)"
  $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x0D); Start-Sleep 1}; if(-not $Control){$null=Wait-Job $job -Timeout 9}; $o+="   after Return: $((Changed $s (Snap $c)) -replace 'bf_a\\ab\d\d\.png,? ?','')"; End-Together 38 }
 'waiting'{   # keys that reach the list while a name's field is open, or waits to open again because files keep coming in. -Extra: Arrows, Emoji, Tab, Esc
  Begin-Together
  $o+="rename pic05: $(Rename-Key ([array]::IndexOf(@(Get-Rows),'pic05.png')))"; Put (Field $List) ''; $s=Snap $c; $r=New-Object Random $Seed; $m=New-Object Collections.Generic.List[string]; $at=0; $gap=0; $log=@()
  $job=Start-ThreadJob -ArgumentList $d { param($d) 1..90|ForEach-Object{ [IO.File]::Copy("$d\pic01.png","$d\ab{0:00}.png" -f $_); Start-Sleep -Milliseconds 90 } }
  $wave=[char]::ConvertFromUtf32(0x1F30A)
  for($i=0;$i -lt $Presses;$i++){
   if((Field $List) -eq [IntPtr]::Zero){$gap++}; $x=$r.NextDouble()
   if($Extra -eq 'Arrows' -and $x -lt 0.25){ $k=(0x25,0x27,0x24,0x23,0x2E)[$r.Next(5)]; [B]::Key($List,$k); switch($k){0x25{if($at){$at--}} 0x27{if($at -lt $m.Count){$at++}} 0x24{$at=0} 0x23{$at=$m.Count} 0x2E{if($at -lt $m.Count){$m.RemoveAt($at)}}} }
   elseif($Extra -eq 'Emoji' -and $x -lt 0.3){ foreach($h in $wave.ToCharArray()){[B]::Post($List,0x102,[int]$h,1)}; $m.Insert($at,$wave); $at++ }
   elseif($x -lt 0.45 -and $at){ [B]::Key($List,0x08); $at--; $m.RemoveAt($at) }
   else{ $l='abcdefghijklmnopqrstuvwxyz0123456789'[$r.Next(36)]; [B]::Key($List,[int][char]([string]$l).ToUpper()); $m.Insert($at,[string]$l); $at++ }
   Start-Sleep -Milliseconds $r.Next(0,45) }
  $want=-join $m; $same=Wait-Until {[B]::Text((Field $List)) -ceq $want} 2500; $o+="   $Presses keys, $gap of them while there was no field; the text is $(if($same){'right'}else{"WRONG: '$([B]::Text((Field $List)))' and not '$want'"}); on $(Field-On); named without Return: $((Changed $s (Snap $c)) -replace 'bf_a\\ab\d\d\.png,? ?','')"
  if($Extra -eq 'Esc'){ [B]::Key($List,0x1B) }elseif($Extra -eq 'Tab'){ [B]::Key($List,0x09) }else{ [B]::Key($List,0x0D) }; $null=Wait-Job $job -Timeout 12; Start-Sleep 1
  $all=Changed $s (Snap $c); $o+="   named $(if($all -like "*gone: ``[bf_a\pic05.png``]*" -and (Test-Path -LiteralPath "$d\$want.png")){'right'}elseif($Extra -eq 'Esc' -and $all -like 'gone: `[`] new: `[*'){'nothing, as Esc should'}else{'NOT right'}): $($all -replace 'bf_a\\ab\d\d\.png,? ?',''); field: $(Say-Field)"; End-Together 32 }
 'gapkeys'{   # what a key does in an open field, and what the same key does while the field waits to open again. The list ends the field (by itself, or by the wheel), and the key is in the queue right behind that
  $wave=[char]::ConvertFromUtf32(0x1F30A); 1..60|ForEach-Object{ Add-File ('q{0:000}.png' -f $_) }; Start-Sleep 3; $o+="rename pic05: $(Rename-Key ([array]::IndexOf(@(Get-Rows),'pic05.png')))"; $s=Snap $c
  function Show-It($t){ $out=''; for($i=0;$i -lt $t.Length;$i++){ $u=[int]$t[$i]; if([char]::IsHighSurrogate($t[$i]) -and $i+1 -lt $t.Length -and [char]::IsLowSurrogate($t[$i+1])){$out+='<emoji>';$i++}elseif($u -ge 32 -and $u -lt 127){$out+=$t[$i]}else{$out+='<{0:X4}>' -f $u} }; "'$out'" }
  function Show-Field($f){ $t=[B]::Text($f); $at=[int]([B]::Send($f,0xB0,0,0) -band 0xFFFF); "$(Show-It $t), caret $(if($at -eq $t.Length){'at the end'}else{"at $at of $($t.Length)"})" }; $bad=0
  $a=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$a); $mid=[B]::XY([int](($a.L+$a.R)/2),[int](($a.T+$a.B)/2)); $down=$true
  foreach($t in @(('Backspace after an emoji',"a$wave",@(0x08)),('an emoji','a',@([int]$wave[0],[int]$wave[1])),('Ctrl+Backspace','one two',@(0x7F)),('the same after a period','one.two',@(0x7F)),('after a hyphen','one-two',@(0x7F)),('after an underscore','one_two',@(0x7F)),('after a space','one two ',@(0x7F)),('on the period','one two.',@(0x7F)),('twice','one two.x',@(0x7F,0x7F)),('on nothing','',@(0x7F)),('on one word','one',@(0x7F)),('on an emoji',"one $wave",@(0x7F)),('and a letter','one two',@(0x7F,0x63)),('and letters','one two ',@(0x7F,0x63,0x61,0x74)),('and letters after a period','one two.',@(0x7F,0x63,0x61,0x74)),('Backspace','ab',@(0x08)),('a letter','ab',@(0x63)),('a colon','ab',@(0x3A)))){
   Put (Field $List) $t[1]; Start-Sleep -Milliseconds 80; foreach($k in $t[2]){[B]::Post((Field $List),0x102,$k,1)}; Start-Sleep -Milliseconds 200; $first=Show-Field (Field $List); $line="   $($t[0]): open field $first"
   foreach($way in 'cancel','wheel'){ $tally=@{}
    foreach($try in 1..5){ if(-not (Wait-Until {(Field $List) -ne [IntPtr]::Zero} 3000)){$tally['no field']++; break}; $f=Field $List; Put $f $t[1]; Start-Sleep -Milliseconds 80
     if($way -eq 'cancel'){[B]::Post($List,0x10B3,0,0)}else{ [B]::Post($List,0x20A,$(if($down){-7864320}else{7864320}),$mid); $down=-not $down }; foreach($k in $t[2]){[B]::Post($List,0x102,$k,1)}
     Start-Sleep -Milliseconds 250; $null=Wait-Until {(Field $List) -ne [IntPtr]::Zero} 2000; $kept=if([B]::IsWindow($f)){', and the field never closed'}else{''}; $then=Show-Field (Field $List); if(-not [string]::Equals($then,$first,'Ordinal')){$bad++}; $tally["$then$kept"]++ }
    $line+="; after the ${way}: $(@($tally.GetEnumerator()|ForEach-Object{"$($_.Value) times $($_.Key)"}) -join ', ')" }
   $o+=$line }
  $o+="   other than in the open field: $bad times"
  $o+="   named meanwhile: $(Changed $s (Snap $c))"
  Put (Field $List) "x$wave"; [B]::Post($List,0x10B3,0,0); [B]::Post($List,0x102,0x08,1); [B]::Post($List,0x102,0x79,1); Start-Sleep -Milliseconds 400; if((Field $List) -ne [IntPtr]::Zero){[B]::Key((Field $List),0x0D)}; Start-Sleep 1; $new=@(Get-ChildItem $d -Filter 'x*'|ForEach-Object{Show-It $_.Name}); $o+="   x and an emoji, then Backspace and y in the gap, then Return: the file is called $($new -join ', ')" }
 'gapends'{   # Return, Tab and Esc right behind the end of the field, as in gapkeys: the first two must give the name, the last must drop it
  Start-Sleep 1; $n=0
  foreach($key in @(('Return',0x0D),('Tab',0x09),('Esc',0x1B))){ foreach($form in 'k{0}.png','k{0} two.png','k{0}.two.png','k{0}'){ $tally=@{}
   foreach($try in 1..$(if($Extra){[int]$Extra}else{4})){ $n++; $own=@(Get-ChildItem $d -File|Sort-Object Name|ForEach-Object Name)[0]; $to=$form -f $n; if(-not (Rename-Key ([array]::IndexOf(@(Get-Rows),$own)))){$tally['no field']++; continue}
    Put (Field $List) $to; Start-Sleep -Milliseconds 80; [B]::Post($List,0x10B3,0,0); [B]::Post($List,0x100,$key[1],1); [B]::Post($List,0x101,$key[1],0xC0000001L); Start-Sleep -Milliseconds 900
    $open=(Field $List) -ne [IntPtr]::Zero; $there=[IO.File]::Exists("$d\$own"); $new=[IO.File]::Exists("$d\$to") -or [IO.File]::Exists("$d\$to.png")
    $what=if($new -and -not $there){'named'}elseif($there -and -not $new){'not named'}else{'BOTH OR NEITHER'}; $tally["$what$(if($open){', the field open'})"]++; if($open){ [B]::Key((Field $List),0x1B); Start-Sleep -Milliseconds 400 } }
   $o+="   $($key[0]), '$form': $(@($tally.GetEnumerator()|ForEach-Object{"$($_.Value) times $($_.Key)"}) -join '; ')" } } }
 'return'{   # Return pressed in the very moment in which the list is read again because of a new file above
  function Count-Now { [B]::Send($List,0x1004,0,0) }; function Until-More($n){ $end=[Environment]::TickCount64+4000; while((Count-Now) -le $n -and [Environment]::TickCount64 -lt $end){[Threading.Thread]::Sleep(1)}; [Environment]::TickCount64 }
  Begin-Together; $n=Count-Now; Add-File 'a00.png'; $seen=Until-More $n; $good=0; $late=0; $wrong=0; $near=''
  foreach($k in 2..12){ $name='pic{0:00}.png' -f $k; Start-Sleep -Milliseconds 300; if(-not (Rename-Key ([array]::IndexOf(@(Get-Rows),$name)))){$o+="   ${name}: no field"; continue}
   Put (Field $List) "z$k.png"; $n=Count-Now; $off=Get-Random -Minimum -30 -Maximum 4
   $at=$seen; while($at+$off -lt [Environment]::TickCount64+150){$at+=1500}; Add-File ('a{0:00}.png' -f $k); $s=Snap $c; $f=Field $List   # the folder is looked at every 1.5 s
   while([Environment]::TickCount64 -lt $at+$off){[Threading.Thread]::Sleep(1)}; [B]::Key($f,0x0D); $t=[Environment]::TickCount64; $seen=Until-More $n; Start-Sleep -Milliseconds 700; $near+="$($seen-$t) "
   $f=Field $List; $on=Field-On; $extra=''; if($f -ne [IntPtr]::Zero){ if($on -notlike "*, $name"){ $extra=' x typed'; [B]::Post($f,0x102,120,1); Start-Sleep -Milliseconds 150 }else{ $late++ }; [B]::Key($f,0x0D); Start-Sleep -Milliseconds 800 }   # a Return that fell on a field just closed is the script's doing
   $now=Snap $c; $lost=@($s.Keys|Where-Object{-not $now.ContainsKey($_) -and $_ -ne "bf_a\$name"}); $right=-not $now.ContainsKey("bf_a\$name") -and $now["bf_a\z$k.png"] -eq $s["bf_a\$name"]
   if($lost){$wrong++; $o+="   ${name}: WRONG FILE. The field was on $on;$extra gone: $($lost -join ', ')"}elseif($right){$good++}else{$o+="   ${name}: not renamed. The field was on $on;$extra now $(Say-Field) on $(Field-On)"}
   $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B); Start-Sleep -Milliseconds 300} }
  $o+="   right: $good ($late only with a second Return), WRONG: $wrong, of 11; Return so many ms before the new row was seen: $near"; End-Together 48 }
 'scrollbar'{   # what makes the list end a name's field by itself. No file may get a name before Return, and then only the right one
  function Bar { $q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q); "$(if(([B]::GetWindowLong($List,-16) -band 0x200000) -ne 0){'bar'}else{'no bar'}) $($q.R)x$($q.B) from row $([B]::Send($List,0x1027,0,0))" }; function Size-To($w,$h){ [void][B]::SetWindowPos($Main,[IntPtr]::Zero,60,60,$w,$h,0x14) }
  function Drag($h,[int]$x,[int]$y,[int]$by){ [B]::Post($h,0x201,1,[B]::XY($x,$y)); 1..6|ForEach-Object{[B]::Post($h,0x200,1,[B]::XY($x+[int]($by*$_/6),$y)); Start-Sleep -Milliseconds 30}; [B]::Post($h,0x202,0,[B]::XY($x+$by,$y)); Start-Sleep -Milliseconds 200 }; function Left-Now { $a=New-Object B+RECT;$b=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$a);[void][B]::GetWindowRect($Pane,[ref]$b); $a.L-$b.L }
  function Letters($text){ foreach($l in $text.ToCharArray()){ $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Post($f,0x102,[int]$l,1)}; Start-Sleep -Milliseconds 40 }; Start-Sleep -Milliseconds 80 }   # -Type: half the name typed before, the rest after
  function Trace($ms){ $t=[Environment]::TickCount64; $was=''; while(([Environment]::TickCount64-$t) -lt $ms){ $now="$([B]::Send($List,0x1004,0,0)) rows from $([B]::Send($List,0x1027,0,0)), $(Say-Field) on $(Field-On)"; if($now -ne $was){ $script:o+="      $([Environment]::TickCount64-$t) ms: $now"; $was=$now }; [Threading.Thread]::Sleep(4) } }   # -Control: what happens on the way
  $page=[B]::Send($List,0x1028,0,0); $n=[B]::Send($List,0x1004,0,0); $more=$page-$n+2; $o+="$n rows, room for $page"; $good=0; $wrong=0; $early=0; $k=0; Begin-Together
  $how=[ordered]@{ 'bar appears'={1..$more|ForEach-Object{Add-File "a$_.png"}}; 'bar already there'={1..$more|ForEach-Object{Add-File "a$_.png"}}; 'files without a bar'={1..($more-3)|ForEach-Object{Add-File "a$_.png"}}
   'bar goes away'={1..10|ForEach-Object{[IO.File]::Delete("$d\a0$_.png")}}; 'bar appears, no scrolling'={1..$more|ForEach-Object{Add-File "zz$_.png"}}; 'few files above the first row'={1..3|ForEach-Object{Add-File "a$_.png"}}; 'scroll bar pressed'={ $q=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$q); $at=[B]::XY($q.R-10,$q.B-10); [B]::Post($List,0xA1,7,$at); Start-Sleep -Milliseconds 120; [B]::Post($List,0x202,0,[B]::XY($q.R-$q.L-10,$q.B-$q.T-10)) }; 'scroll bar clicked'={ [B]::Post($List,0x115,1,0); Start-Sleep -Milliseconds 60; [B]::Post($List,0x115,1,0); [B]::Post($List,0x115,8,0) }; 'wheel'={ $q=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$q); [B]::Post($List,0x20A,-120*65536,[B]::XY($q.L+200,$q.T+300)) }
   'above go, from the top'={1..10|ForEach-Object{[IO.File]::Delete("$d\a0$_.png")}}; 'above go, its row number stays'={1..10|ForEach-Object{[IO.File]::Delete("$d\a0$_.png")}}; 'above go, its row number goes, bar stays'={1..10|ForEach-Object{[IO.File]::Delete("$d\a0$_.png")}}; 'some above go, bar stays'={1..3|ForEach-Object{[IO.File]::Delete("$d\a0$_.png")}}; 'below go, no scrolling'={1..10|ForEach-Object{[IO.File]::Delete("$d\zz0$_.png")}}
   'window lower'={Size-To 2100 800}; 'window narrower'={Size-To 1300 1300}
   'sidebar edge dragged'={ $w=New-Object B+RECT;$p2=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$w);[void][B]::GetWindowRect($Pane,[ref]$p2); $x=$w.L-$p2.L-3; $y=[int](($p2.B-$p2.T)/2); Drag $Pane $x $y (-60); $script:o+="      the list began at $($w.L-$p2.L), now at $(Left-Now)" }
   'column edge dragged'={ $h=[B]::Kid($List,'SysHeader32',$true); $wide=[int][B]::Send($List,0x101D,0,0); Drag $h ($wide-1) 12 (-80); $script:o+="      the first column was $wide wide, now $([B]::Send($List,0x101D,0,0))" }
   'size slider dragged'={ $q=New-Object B+RECT;[void][B]::GetClientRect($Pane,[ref]$q); $r0=[B]::ItemRect($List,0,0); Drag $Pane ($q.R-226) ($q.B-25) 90; Start-Sleep -Milliseconds 300; $r1=[B]::ItemRect($List,0,0); $script:o+="      a row was $($r0.B-$r0.T) high, now $($r1.B-$r1.T)" }
   'edge dragged'={ $q=New-Object B+RECT;[void][B]::GetClientRect($Pane,[ref]$q); $y=[int]($q.B/2); $x=$q.R-4; [B]::Post($Pane,0x201,1,[B]::XY($x,$y)); 1..6|ForEach-Object{[B]::Post($Pane,0x200,1,[B]::XY($x-30*$_,$y)); Start-Sleep -Milliseconds 30}; [B]::Post($Pane,0x202,0,[B]::XY($x-180,$y)) } }
  $todo=if($Ways){$Ways -split ';'}else{@($how.Keys)}
  foreach($what in $todo){ $k++
   $also=@(if($what -eq 'above go, its row number stays'){'zy1','zy2','zy3'}elseif($what -eq 'above go, its row number goes, bar stays'){1..10|ForEach-Object{"a1x$_"}}); foreach($x in $also){ Add-File "$x.png" }; if($also){ $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $n+$also.Count} 5000; $n+=$also.Count }
   if($what -in 'bar goes away','above go, from the top','above go, its row number stays','above go, its row number goes, bar stays','some above go, bar stays','bar already there'){ 1..10|ForEach-Object{ Add-File "a0$_.png" }; $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $n+10} 5000; Start-Sleep -Milliseconds 300 }
   if($what -in 'few files above the first row','wheel','scroll bar clicked','scroll bar pressed','below go, no scrolling'){ 1..10|ForEach-Object{ Add-File "zz0$_.png" }; $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $n+10} 5000; Start-Sleep -Milliseconds 300; $null=[B]::Send($List,0x1013,0,0) }
   if($what -eq 'above go, from the top'){ $null=[B]::Send($List,0x1013,0,0); Start-Sleep -Milliseconds 200 }
   if(-not (Rename-Key ([array]::IndexOf(@(Get-Rows),'pic05.png')))){$o+="   ${what}: no field"; continue}
   if($Type){ Put (Field $List) ''; Letters 'half' }else{ [B]::SetText((Field $List),"half$k.png"); $null=[B]::Send((Field $List),0xB1,2,4); }; $bar0=Bar; & $how[$what]; $s=Snap $c; if($Control){ Trace 5000 }else{ Start-Sleep -Milliseconds 2500 }; $on="$(Say-Field) on $(Field-On)"; $bars="$bar0 to $(Bar)"; if($what -like 'window*' -or $what -like 'above go*' -or $what -like 'size slider*'){ Pic $Main "watch-$($what -replace '\W+','-')-$PID" }
   if($Type){ Letters "$k.png"; $on="$(Say-Field) on $(Field-On)" }
   $kept=$on -eq $(if($Type){"field 'half$k.png', selected 9 to 9 on $(Field-On)"}else{"field 'half$k.png', selected 2 to 4 on $(Field-On)"}) -and $on -like '*, pic05.png'
   $unasked=(Test-Path "$d\half$k.png") -or $s.ContainsKey("bf_a\half$k.png"); if($unasked){$early++; $o+="   $what, ${bars}: NAMED WITHOUT RETURN. $on"}
   $f=Field $List; $x=$on -notlike '*, pic05.png'; if($f -ne [IntPtr]::Zero){ if($x){[B]::Post($f,0x102,120,1); Start-Sleep -Milliseconds 150}; [B]::Key($f,0x0D); Start-Sleep -Milliseconds 800 }; $now=Snap $c
   $lost=@($s.Keys|Where-Object{-not $now.ContainsKey($_) -and $_ -notin 'bf_a\pic05.png',"bf_a\half$k.png"}); $right=$now["bf_a\half$k.png"] -and $now["bf_a\half$k.png"] -eq $s['bf_a\pic05.png']
   if($lost){$wrong++; $o+="   $what, ${bars}: WRONG FILE. $on; gone: $($lost -join ', ')"; foreach($g in $lost){[IO.File]::Copy("$d\pic10.png","$c\$g",$true)}}elseif($right -and -not $unasked -and -not $kept){$o+="   $what, ${bars}: right file, but text or caret changed. $on"}elseif($right -and -not $unasked){$good++; $o+="   $what, ${bars}: right"}elseif(-not $unasked){$o+="   $what, ${bars}: not renamed. $on; new: $(@($now.Keys|Where-Object{-not $s.ContainsKey($_)}) -join ', '), pic05.png still there: $($now.ContainsKey('bf_a\pic05.png'))"}
   $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B); Start-Sleep -Milliseconds 300}; Size-To 2100 1300
   Get-ChildItem $d -File|Where-Object{$_.Name -match '^(a\d|x|zz\d)'}|ForEach-Object{$_.Delete()}; if(Test-Path "$d\half$k.png"){[IO.File]::Move("$d\half$k.png","$d\pic05.png",$true)}; if(-not (Test-Path "$d\pic05.png")){[IO.File]::Copy("$d\pic10.png","$d\pic05.png")}
   $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $n -and 'pic05.png' -in (Get-Rows)} 5000; Start-Sleep -Milliseconds 300 }
  $o+="   right: $good, WRONG: $wrong, WITHOUT RETURN: $early, of $($todo.Count)"; End-Together ($todo.Count*8+6) }
 'shrink'{   # files go away while the list is scrolled down. Are the rows that are left still drawn? -Type: with a name half typed, which must stay. -Control: with a row selected
  function As-Shown { $q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q); $b=New-Object Drawing.Bitmap $q.R,$q.B; $g=[Drawing.Graphics]::FromImage($b); $dc=$g.GetHdc(); [B]::Copy($List,$dc,$q.R,$q.B); $g.ReleaseHdc($dc); $g.Dispose(); $b }
  # Does what's shown differ from the list drawn anew? The field's own rows are left out: its caret blinks.
  function Old-Picture { $a=As-Shown; [void][B]::RedrawWindow($List,[IntPtr]::Zero,[IntPtr]::Zero,0x105); Start-Sleep -Milliseconds 250; $b=As-Shown; $f=Field $List; $t0=-1;$t1=-1; if($f -ne [IntPtr]::Zero){ $r=New-Object B+RECT;$l=New-Object B+RECT;[void][B]::GetWindowRect($f,[ref]$r);[void][B]::GetWindowRect($List,[ref]$l); $t0=$r.T-$l.T-4;$t1=$r.B-$l.T+4 }
   $n=0; for($y=2;$y -lt [Math]::Min($a.Height,$b.Height);$y+=5){ if($y -ge $t0 -and $y -le $t1){continue}; for($x=30;$x -lt [Math]::Min($a.Width,$b.Width)-4;$x+=4){ if($a.GetPixel($x,$y).ToArgb() -ne $b.GetPixel($x,$y).ToArgb()){$n++} } }; $a.Dispose(); $b.Dispose(); $n }
  function Drawn { $q=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$q); $w=$q.R-$q.L; $h=$q.B-$q.T; $b=New-Object Drawing.Bitmap $w,$h; $g=[Drawing.Graphics]::FromImage($b); $dc=$g.GetHdc(); [void][B]::PrintWindow($List,$dc,2); $g.ReleaseHdc($dc); $g.Dispose()
   $e=New-Object B+RECT; [void][B]::GetWindowRect([IntPtr][B]::Send($List,0x101F,0,0),[ref]$e); $r=[B]::ItemRect($List,0,0); $row=$r.B-$r.T; $n=0
   for($y=$e.B-$e.T; $y+$row -le $h; $y+=$row){ $c0=$b.GetPixel(4,$h-4).ToArgb(); $ink=0; for($yy=$y+[int]($row*0.3); $yy -lt $y+$row*0.7; $yy+=2){ for($x=60;$x -lt 330;$x+=3){ if($b.GetPixel($x,$yy).ToArgb() -ne $c0){$ink++} } }; if($ink -gt 5){$n++} }; $b.Dispose()
   $rows=[B]::Send($List,0x1004,0,0); $top=[B]::Send($List,0x1027,0,0); $page=[B]::Send($List,0x1028,0,0); $want=[Math]::Min($rows,$page); "$rows rows, first shown $top, room for $page, $n drawn$(if($n -lt $want-1){"  <-- $($want-$n) MISSING"})" }
  $stale=0; $g=[Drawing.Graphics]::FromHwnd($List); $g.FillRectangle([Drawing.Brushes]::Red,60,200,200,60); $g.Dispose(); $o+="   control, a red box painted over the list: $(Old-Picture) points differ, then $(Old-Picture)"
  Begin-Together;   $bad=0; $held=0; $cuts=[ordered]@{ 'above go, bar goes'=@(13,'a0*',10); 'above go, bar stays'=@(20,'a0*',5); 'below go, bar goes'=@(13,'zz*',10); 'below go, bar stays'=@(20,'zz*',5); 'all but few go'=@(13,'pic*',12); 'field row just past the end'=@(10,'a0*',10); 'field row the last one left'=@(11,'a0*',10); 'above go, half of them'=@(20,'a0*',12) }
  foreach($what in $cuts.Keys){ $n=[B]::Send($List,0x1004,0,0); $add,$mask,$go=$cuts[$what]; $pre=if($mask -like 'zz*'){'zz0'}else{'a0'}
   1..$add|ForEach-Object{ Add-File ('{0}{1:00}.png' -f $pre,$_) }; $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $n+$add} 5000; $all=$n+$add; $null=[B]::Send($List,0x1013,$all-1,0); Start-Sleep -Milliseconds 400; if($Type){ $null=Rename-Key ([array]::IndexOf(@(Get-Rows),'pic05.png')); $half="half $what.png"; [B]::SetText((Field $List),$half); $null=[B]::Send((Field $List),0xB1,2,4) }elseif($Control){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'pic05.png')); [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 400 }; $before=Drawn
   $gone=@(Get-ChildItem $d -File -Filter $mask|Where-Object Name -ne 'pic05.png'|Sort-Object Name|Select-Object -First $go); $keep=@{}; foreach($f in $gone){ $keep[$f.Name]=[IO.File]::ReadAllBytes($f.FullName); $f.Delete() }
   $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $all-$gone.Count} 5000; Start-Sleep -Milliseconds 600; $old=Old-Picture; if($old -gt 0){$stale++; $o+="      ${what}: OLD PICTURE, $old points differ from the list drawn anew"}; $after=Drawn; if($after -like '*MISSING*'){$bad++; Pic $Main "shrink-$($what -replace '\W+','-')-$PID"}; $o+="   ${what}: before $before; after $after"
   if($after -like '*MISSING*'){ Start-Sleep 3; $o+="      3 s later: $(Drawn)"; $q=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$q); [B]::Post($List,0x20A,-120*65536,[B]::XY($q.L+200,$q.T+300)); Start-Sleep -Milliseconds 500; $o+="      wheel down: $(Drawn)"; [B]::Post($List,0x20A,120*65536,[B]::XY($q.L+200,$q.T+300)); Start-Sleep -Milliseconds 500; $o+="      wheel up: $(Drawn)"; [B]::Key($List,0x28); Start-Sleep -Milliseconds 500; if($Type){ $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B)}; Start-Sleep -Milliseconds 600; $o+="      after Esc: $(Drawn)" }; $o+="      arrow down: $(Drawn)" }
   $f=Field $List; if($Type){ $say="$(Say-Field) on $(Field-On)"; if($say -like "field '$half', selected 2 to 4 on *, pic05.png"){$held++}else{$o+="      field NOT as it was: $say"}; if(Test-Path "$d\$half"){$o+="      NAMED WITHOUT RETURN"} }; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B); Start-Sleep -Milliseconds 400}
   foreach($f in $keep.Keys){ if($f -like 'pic*'){[IO.File]::WriteAllBytes("$d\$f",$keep[$f])} }; Get-ChildItem $d -File|Where-Object{$_.Name -match '^(a0|zz)'}|ForEach-Object{$_.Delete()}; $null=Wait-Until {[B]::Send($List,0x1004,0,0) -eq $n} 5000; Start-Sleep -Milliseconds 300 }
  $o+="   rows missing in $bad, an old picture in $stale of $($cuts.Count)$(if($Type){"; field as it was in $held of $($cuts.Count)"})"; End-Together 78 }
 'confirm'{   # alone. What gives a name, and what mustn't: Return, Tab, a click or the keyboard going elsewhere do, Esc and hiding Browse don't
  $other='Add-Type -AssemblyName System.Windows.Forms; $f=[Windows.Forms.Form]::new(); $f.Text=''another program (test)''; $f.Size=''300,150''; $t=[Windows.Forms.Timer]::new(); $t.Interval=2200; $t.add_Tick({$f.Close()}); $f.add_Shown({$f.Activate();$t.Start()}); [Windows.Forms.Application]::Run($f)'
  # Only a program that's in front may put another one there: a small window comes up, and hands over to Blaze.
  $bring='Add-Type -AssemblyName System.Windows.Forms; Add-Type -Name U -Namespace W -MemberDefinition ''[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);''; $f=[Windows.Forms.Form]::new(); $f.Size=''200,100''; $t=[Windows.Forms.Timer]::new(); $t.Interval=500; $t.add_Tick({$null=[W.U]::SetForegroundWindow([IntPtr]MAIN);$f.Close()}); $f.add_Shown({$f.Activate();$t.Start()}); [Windows.Forms.Application]::Run($f)'
  function Run-Small($text){ $null=Start-Process (Get-Process -Id $PID).Path -NoNewWindow -ArgumentList '-NoProfile','-EncodedCommand',([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($text))) }
  function At-Row($name){ RowPt ([array]::IndexOf(@(Get-Rows),$name)) }; $k=0; $good=0
  $how=[ordered]@{ 'Return'=$true,{[B]::Key($f,0x0D)}; 'Tab'=$true,{[B]::Key($f,0x09)}; 'Esc'=$false,{[B]::Key($f,0x1B)}; 'click on another row'=$true,{$x,$y=At-Row 'pic08.png';[B]::Click($List,$x,$y)}
   'right-click on another row'=$true,{$x,$y=At-Row 'pic09.png';[B]::Post($List,0x204,2,[B]::XY($x,$y));[B]::Post($List,0x205,0,[B]::XY($x,$y))}; 'click below the rows'=$true,{$q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q);[B]::Click($List,60,$q.B-30)}
   'double-click on another file'=$true,{$x,$y=At-Row 'pic08.png';[B]::Dbl($List,$x,$y); Start-Sleep -Milliseconds 1200; $script:o+="      Blaze shows: $([B]::Text($Main))"}; 'click on a heading'=$true,{$r0=(Get-Rows)[0]; [B]::Click([B]::Kid($List,'SysHeader32',$true),150,12); Start-Sleep -Milliseconds 700; $script:o+="      first row before: $r0, after: $((Get-Rows)[0])"}; 'click in the filter'=$true,{[B]::Click((Ctl 4),30,10)}; 'Up button'=$true,{[B]::Click((Ctl 3),12,12); Start-Sleep -Milliseconds 800; $script:o+="      the list has $([B]::Send($List,0x1004,0,0)) rows now"}
   'click in the sidebar'=$true,{$null=[B]::Send($Tree,0x1114,0,([B]::TreeItems($Tree)|Where-Object Name -ceq 'bf_big'|Select-Object -First 1).H); Start-Sleep -Milliseconds 200; $i=[B]::TreeItems($Tree)|Where-Object Name -ceq 'bf_big'|Select-Object -First 1; if($i){[B]::Click($Tree,$i.X,$i.Y)}}; 'address bar'=$true,{$null=Open-Address}; 'Browse hidden'=$false,{$null=Cmd 'View>Browse'}
   'another program'=$true,{ Run-Small $other; $front=Wait-Until {$h=[B]::GetForegroundWindow(); $h -ne $Main -and $h -ne [IntPtr]::Zero} 5000; $script:o+="      it came to the front: $front" } }
  $todo=if($Ways){$Ways -split ";"}else{@("another program")+@($how.Keys|Where-Object{$_ -ne "another program"})}   # that one first, while Blaze is in front
  foreach($what in $todo){ $k++; $gives,$do=$how[$what]; if($what -eq 'another program'){ if([B]::GetForegroundWindow() -ne $Main){ Run-Small ($bring -replace 'MAIN',[long]$Main) }; $null=Wait-Until {[B]::GetForegroundWindow() -eq $Main} 6000; Start-Sleep -Milliseconds 400 }; if(-not (Rename-Key ([array]::IndexOf(@(Get-Rows),'pic05.png')))){$o+="   ${what}: no field"; continue}; $f=Field $List; Put $f "given$k.png"; Start-Sleep -Milliseconds 250; $s=Snap $c
   if($what -eq 'another program'){ $o+="      Blaze in front before: $([B]::GetForegroundWindow() -eq $Main)" }; & $do; Start-Sleep -Milliseconds 1200; $now=Snap $c; if($what -like 'right-click*' -and -not $now["bf_a\given$k.png"]){ $o+="      not yet while the menu is open"; [B]::Key((Popup),0x1B); Start-Sleep -Milliseconds 900; $now=Snap $c }; $named=$now["bf_a\given$k.png"] -and $now["bf_a\given$k.png"] -eq $s['bf_a\pic05.png']; $lost=@($s.Keys|Where-Object{-not $now.ContainsKey($_) -and $_ -ne 'bf_a\pic05.png'})
   $ok=[bool]$named -eq $gives -and -not $lost -and (Field $List) -eq [IntPtr]::Zero; if($ok){$good++}; $o+="   ${what}: $(if($ok){'right'}else{'WRONG'}), $(if($named){'named'}else{'not named'})$(if($lost){", OTHER FILES GONE: $($lost -join ', ')"}); $(Say-Field)"
   if($what -in 'click in the sidebar','Up button'){Go $d; Start-Sleep 1}
   if((Popup) -ne [IntPtr]::Zero){[B]::Key((Popup),0x1B); Start-Sleep -Milliseconds 300}; $e=Ctl 12; if($e){[B]::Key($e,0x1B); Start-Sleep -Milliseconds 300}; if(-not [B]::IsWindowVisible($Pane)){$null=Cmd 'View>Browse'; Find-Bf; Start-Sleep -Milliseconds 800; $o+="      Browse is back: $(Say-Field)"}
   $g=Field $List; if($g -ne [IntPtr]::Zero){[B]::Key($g,0x1B); Start-Sleep -Milliseconds 300}; if($what -eq 'another program'){Start-Sleep -Milliseconds 2500}
   if(Test-Path "$d\given$k.png"){[IO.File]::Move("$d\given$k.png","$d\pic05.png")}; $null=Wait-Until {'pic05.png' -in (Get-Rows)} 5000; Start-Sleep -Milliseconds 300 }
  $o+="   right: $good of $($todo.Count)" }
 'newfolder'{   # Blaze's own new folder is a change too
  $q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q); $x=$q.R-8;$y=$q.B-8; [B]::Post($List,0x204,2,[B]::XY($x,$y));[B]::Post($List,0x205,0,[B]::XY($x,$y)); $o+=Menu-Pick 'New folder'
  $o+="field opens: $(Until {(Field $List) -ne [IntPtr]::Zero})"; $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::SetText($f,'my folder')}; Start-Sleep 4; $o+="4 s later: $(Say-Field)"
  $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x0D); Start-Sleep 1}; $o+="folders: $((Get-ChildItem $d -Directory).Name -join ', ')" }
 'address'{
  $o+="address opens: $(Open-Address)"; [B]::SetText((Ctl 12),"$c\bf_"); 1..12|ForEach-Object{ Add-File "n$_.png"; Start-Sleep -Milliseconds 300 }
  $e=Ctl 12; $o+="after 12 new files: $(if($e){"field '$([B]::Text($e))'"}else{'FIELD CLOSED'}), $([B]::Send($List,0x1004,0,0)) rows"; if($e){[B]::SetText($e,"$c\bf_b"); Start-Sleep -Milliseconds 300; [B]::Key($e,0x0D)}; Start-Sleep 1; $o+="Return goes there: $((Address) -like '*bf_b')" }
 'menu'{   # Rename from a menu that was open for a while: once as it is, once with a new file coming in above meanwhile
  foreach($new in '','aa-new.png'){
   $s=Snap $c; $o+="menu on pic05.png, $(if($new){'a new file meanwhile'}else{'nothing new'}): $(Row-Menu 'pic05.png')"; if($new){Add-File $new}; Start-Sleep 4
   $o+="   $(Menu-Pick 'Rename'); field opens: $(Until {(Field $List) -ne [IntPtr]::Zero} 1500)"; Start-Sleep 2; $o+="   2 s later: $(Say-Field)"
   $f=Field $List; if($f -ne [IntPtr]::Zero){Put $f 'renamed.png';[B]::Key($f,0x0D);Start-Sleep 1}
   $o+="   $(Changed $s (Snap $c))"; if(Test-Path "$d\renamed.png"){ [IO.File]::Move("$d\renamed.png","$d\pic05.png"); $null=Until {'pic05.png' -in (Rows-Now)} } } }
 'grow'{   # a file that another program writes for a while, keeping it open: the size in the list, and the one Windows has in the folder.
           # -Above: so many files above it, so it's out of view, until 12 s after it's closed. -Stall 4,30: nothing is written between those seconds.
  $said=''; $seen=$false; $fs=[IO.File]::Open("$d\$Name",'Create','Write','ReadWrite'); $head=[IO.File]::ReadAllBytes("$d\pic01.png"); $fs.Write($head,0,$head.Length); $more=[byte[]]::new(300KB)
  $t=[Environment]::TickCount64; $next=0; $open=$true; $o+="another row says '$([B]::ItemText($List,3,2))'"
  while(($s=([Environment]::TickCount64-$t)/1000) -lt $Grow+26){
   if($open -and $s -ge $Grow){ $size=$fs.Length; $fs.Dispose(); $open=$false; $o+="   {0,5:n1} s: closed, {1:n0} KB" -f $s,($size/1KB) }
   if($open -and $s -ge $next){ if($s -lt $Stall[0] -or $s -ge $Stall[1]){ $fs.Write($more,0,$more.Length); $fs.Flush() }; $next++ }
   if($Above -and $s -ge $Grow+12 -and -not $seen){ $seen=$true; $null=[B]::Send($List,0x1013,[array]::IndexOf(@(Get-Rows),$Name),0); $o+="   {0,5:n1} s: scrolled to it" -f $s; Start-Sleep -Milliseconds 500 }
   $row=[array]::IndexOf(@(Get-Rows),$Name); $shown=if($row -ge 0){[B]::ItemText($List,$row,2)}else{'not listed'}
   $dir=([IO.DirectoryInfo]$d).EnumerateFiles($Name)|Select-Object -First 1 -ExpandProperty Length
   $now="Blaze '$shown', the folder says $([int]($dir/1KB)) KB"; if($now -ne $said){ $o+="   {0,5:n1} s: {1}{2}" -f $s,$now,$(if([B]::GetForegroundWindow() -eq $Main){', Blaze in front'}); $said=$now }
   Start-Sleep -Milliseconds 200 }
  Go $d; Start-Sleep 2; $row=[array]::IndexOf(@(Get-Rows),$Name); $null=[B]::Send($List,0x1013,$row,0); Start-Sleep 1; $o+="after going there again: '$([B]::ItemText($List,$row,2))'" }
 'select'{   # Delete means the selected file, just before and just after the list is read again
  $n=5; foreach($wait in 0,700,1500,1700,2000,3000){
   $name='pic{0:00}.png' -f $n; $n++; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$name)); [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 400; $s=Snap $c; Add-File "a$wait.png"; Start-Sleep -Milliseconds $wait
   $sel=Selected; [B]::Key($Main,0x2E); Start-Sleep 1; $o+="clicked $name, new file above, ${wait} ms: selected $sel; $(Changed $s (Snap $c))"; Start-Sleep 2 } }
 'folder'{   # the listed folder, and the one it's in, renamed by somebody else: by a program, and as Explorer does it
  function Shell-Rename($path,$to){ (New-Object -ComObject Shell.Application).NameSpace((Split-Path $path)).ParseName((Split-Path $path -Leaf)).Name=$to; Test-Path (Join-Path (Split-Path $path) $to) }
  $leaf=Split-Path $c -Leaf; $empty={[B]::Send($List,0x1004,0,0) -eq 0}; $full={[B]::Send($List,0x1004,0,0) -eq 15}
  Rename-Item $d 'bf_a2'; $o+="listed folder renamed, list empty: $(Until $empty)"; Pic $Main 'watch-gone'; Rename-Item "$c\bf_a2" 'bf_a'; $o+="and back, by itself: $(Until $full)"; Go $d; $o+="after going there again: $(Until $full)"
  $o+="the folder above, as Explorer does it: $(Shell-Rename $c "$leaf-x"), list empty: $(Until $empty)"; $o+="back: $(Shell-Rename "$c-x" $leaf), by itself: $(Until $full)"; Go $d; $o+="after going there again: $(Until $full)" }

 } }catch{$o+="script: line $($_.InvocationInfo.ScriptLineNumber) $($_.Exception.Message)"}
finally{ if($Front){ $o+="Blaze in front at the end: $([B]::GetForegroundWindow() -eq $Main)" }; $o+=(Stop-Bf) -join ' '; $o -join "`n" }
