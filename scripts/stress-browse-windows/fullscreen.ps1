# Browse in full screen, there and back. It takes the whole screen for about half a minute: tell whoever is using the PC first.
# keys: F from the photo and F11 from the list, where a letter looks for a name, the arrows, a folder and a name while it's full. field: a name is being typed when it begins or ends.
# turns: many times one after the other, while another program makes and deletes files.
param([ValidateSet('keys','field','turns')][string]$Case='keys',[int]$Turns=12)
. "$PSScriptRoot\common.ps1"
Add-Type -AssemblyName System.Windows.Forms
$c="$BF\c-full-$Case-$PID"; & "$PSScriptRoot\corpus.ps1" -At "$BF\src-full-$PID" -Big 0|Out-Null; $from=@(Get-ChildItem "$BF\src-full-$PID\bf_a\pic*.png"|ForEach-Object FullName)
foreach($f in 'in\i1.png','in\i2.png','a.png','b.png','c.png','d.png','e.png'){ $null=New-Item -ItemType Directory -Force (Split-Path "$c\$f"); [IO.File]::Copy($from[$k++%$from.Count],"$c\$f") }; Mark-Files $c
$o=@("== fullscreen $Case"); $checks=0; $bad=0
function Expect($what,$got,$want){ $script:checks++; $g="$($got -join ' ')"; $w="$($want -join ' ')"; if([string]::Equals($g,$w,'Ordinal')){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      got  $g`n      want $w" } }
function Rect($h){ $r=New-Object B+RECT; [void][B]::GetWindowRect($h,[ref]$r); "$($r.L),$($r.T),$($r.R),$($r.B)" }
function Is-Full { $r=New-Object B+RECT; [void][B]::GetWindowRect($Main,[ref]$r); $s=[Windows.Forms.Screen]::FromHandle($Main).Bounds; $r.L -le $s.Left -and $r.T -le $s.Top -and $r.R -ge $s.Right -and $r.B -ge $s.Bottom }
function Turn($on,$vk=0x7A){ [B]::Key($Main,$vk); $ok=Wait-Until {(Is-Full) -eq $on} 3000; Start-Sleep -Milliseconds 700; $ok }
function Title { ([B]::Text($Main) -split ' ')[0] }
function Selected { $i=[int][B]::Send($List,0x100C,-1,2); if($i -lt 0){'nothing'}else{[B]::ItemText($List,$i,0)} }
function Click-Row($name){ $i=[array]::IndexOf(@(Get-Rows),$name); if($i -lt 0){ $script:o+="   script: no row $name"; return }; $x,$y=RowPt $i; [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 450 }
function Say { "full $(Is-Full), window $(Rect $Main), pane in sight $([B]::IsWindowVisible($Pane)) at $(Rect $Pane), list $(Rect $List), selected $(Selected), photo $(Title)" }
try{ Start-Bf $c "full-$Case-$PID" 1800 1200; Start-Sleep 1; $all='in','a.png','b.png','c.png','d.png','e.png'; $s0=Snap $c
 $win=Rect $Main; $lst=Rect $List; $o+="   $(Say)"
 switch($Case){
 'keys'{
  Click-Row 'b.png'; foreach($where in 'the photo','the list'){
   if($where -eq 'the photo'){ [B]::Click($Main,1500,700) }else{ Click-Row 'b.png' }; Start-Sleep -Milliseconds 300; $ok=Turn $true $(if($where -eq "the photo"){0x46}else{0x7A}); Expect "full screen from ${where}" $ok $true; $o+="   $(Say)"; Pic $Main "full-$PID-$($where -replace ' ','-')"
   $was=Title; [B]::Key($Main,0x27); Start-Sleep -Milliseconds 600; $o+="   Right: photo $was, then $(Title)"
   if([B]::IsWindowVisible($Pane)){ Expect 'the rows in full screen' (Get-Rows) $all; Click-Row 'd.png'; Expect 'a click on d there' (Title) 'd.png'; Expect 'F2 opens the field there' (Start-Rename 'd.png') $true; Pic $Main "full-$PID-field"; [B]::Key((Field $List),0x1B); Start-Sleep -Milliseconds 400 }
   $ok=Turn $false; Expect 'F11 again: a window' $ok $true; Expect 'the window is where it was' (Rect $Main) $win; Expect 'the list is where it was' (Rect $List) $lst; Expect 'the rows' (Get-Rows) $all; Click-Row 'b.png'; Expect 'a click on b' (Title) 'b.png' } }
 'field'{
  foreach($n in 1,2){ $full=$n -eq 2; if($full){ $null=Turn $true }; if(-not [B]::IsWindowVisible($Pane)){ $o+='   no Browse in full screen'; $null=Turn $false; break }
   Expect "$(if($full){'in full screen'}else{'in the window'}): the field opens" (Start-Rename 'c.png') $true; $f=Field $List; [B]::SetText($f,'xyz.png'); $null=[B]::Send($f,0xB1,3,3); [B]::Key($f,0x46); Start-Sleep -Milliseconds 500; $o+="   F in the field: full $(Is-Full), its text '$(if((Field $List) -ne [IntPtr]::Zero){[B]::Text((Field $List))}else{'(closed)'})'"
   $o+="   $(Cmd '*>*Full Screen*')"; $now=Is-Full; $fl=Field $List; $o+="   the menu's Full Screen: full $now, field $(if($fl -ne [IntPtr]::Zero){"open with '$([B]::Text($fl))'"}else{'closed'}); $(Changed $s0 (Snap $c)); rows $(@(Get-Rows) -join ' ')"; Pic $Main "full-$PID-with-field-$n"
   if($fl -ne [IntPtr]::Zero){ [B]::Key($fl,0x1B); Start-Sleep -Milliseconds 500 }; if((Changed $s0 (Snap $c)) -notlike 'gone: `[`] new: `[`]*'){ $o+="   $(Cmd 'Edit>Undo*')" }; if(Is-Full){ $null=Turn $false }; Expect 'the disk is as before' (Changed $s0 (Snap $c)) 'gone: [] new: [] other content: []'; Expect 'the window is where it was' (Rect $Main) $win } }
 'turns'{
  $slow=0; for($n=1;$n -le $Turns;$n++){ $on=$n%2 -eq 1; $f="$c\new$n.png"; if($n%3 -eq 0){ [IO.File]::Delete("$c\new$($n-1).png") }else{ [IO.File]::Copy($from[$n%$from.Count],$f) }; $t=[Environment]::TickCount64; [B]::Key($Main,0x7A); if(-not (Wait-Until {(Is-Full) -eq $on} 3000)){ $o+="   turn ${n}: still full $(Is-Full)"; $bad++ }; $slow=[Math]::Max($slow,[Environment]::TickCount64-$t); Start-Sleep -Milliseconds (60,250,500)[$n%3]; if([B]::Send($Main,0,0,0,2000) -eq [long]::MinValue){ $o+="   HANG at turn $n"; break } }
  if(Is-Full){ $null=Turn $false }; Start-Sleep 1; $o+="   $Turns turns, the slowest $slow ms"; Expect 'the window is where it was' (Rect $Main) $win; Expect 'the list is where it was' (Rect $List) $lst; $files=@(Get-ChildItem $c -Filter *.png|ForEach-Object Name)
  $null=Wait-Until {@(Get-Rows).Count -eq $files.Count+1} 4000; Expect 'the rows are the files' (@(Get-Rows)|Sort-Object) (@('in')+$files|Sort-Object) } }
}catch{ $o+="   script: line $($_.InvocationInfo.ScriptLineNumber) $_" }finally{ $o; "$checks checks, $bad wrong"; if($P -and (Is-Full)){ [B]::Key($Main,0x7A); Start-Sleep 1 }; "stop: $(Stop-Bf)"; Get-Content "$BF\full-$Case-$PID.err" -EA SilentlyContinue|Select-Object -Last 6; "pictures: full-$PID-*" }
