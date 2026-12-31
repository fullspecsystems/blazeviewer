# Does Blaze come to the front, and do the keys go to it? This is the one script that uses the real mouse and real keys, because Windows only lets a program come
# forward for real input. A real key is only pressed while the test's Blaze or the test's own Explorer window is in front.
# drop: a photo is dragged from Explorer onto Blaze, and Right is pressed at once; first side by side, then with Explorer maximized behind Blaze.
# start: a second start hands its photo to a Blaze that's behind another window, or minimized. It comes from a window of the script, not from Explorer: a start from
# Explorer would run in the real profile, where a newer Blaze moves the speech models. dialog: Ctrl+, opens Settings in front, and Esc closes it.
# side: the mouse's side buttons, over the photo and over Browse's list, and two fast clicks on Back.
param([ValidateSet('all','drop','start','dialog','side')][string]$Case='all')
. "$PSScriptRoot\common.ps1"
. "$PSScriptRoot\real.ps1"
# Windows tells a window like this one when a button in the taskbar flashes.
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Windows.Forms.Primitives,System.ComponentModel.Primitives,System.Collections -TypeDefinition 'using System;using System.Collections.Generic;using System.Runtime.InteropServices;using System.Windows.Forms;public class Flashes:NativeWindow{[DllImport("user32.dll")]static extern bool RegisterShellHookWindow(IntPtr h);[DllImport("user32.dll",CharSet=CharSet.Unicode)]static extern int RegisterWindowMessageW(string s);readonly int m;public readonly List<long> Of=new List<long>();public bool Ready;
 public Flashes(){CreateHandle(new CreateParams());m=RegisterWindowMessageW("SHELLHOOK");Ready=RegisterShellHookWindow(Handle);}protected override void WndProc(ref Message a){if(a.Msg==m&&(long)a.WParam==0x8006)Of.Add((long)a.LParam);base.WndProc(ref a);}}'
$name="front-$Case-$PID"; $c="$BF\c-$name"; $o=@("== front $Case"); $checks=0; $bad=0
function Title { [B]::Text($Main) }
function Photo-In($t){ if($t -match 'shot-(\d+)'){ [int]$Matches[1] }else{ 0 } }
function Expect($what,$ok,$got){ $script:checks++; if($ok){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      $got"; if(-not $P.HasExited){ Pic $Main "$name-wrong$bad" } } }
# Everything that changes from now on, with times: the title, which program is in front, and the taskbar. After $keyAt ms it presses Right, once.
function Follow([int]$ms,[int]$keyAt=-1){ $t=[Environment]::TickCount64; $was='','' ; $line=@(); $pressed=$keyAt -lt 0; $flash.Of.Clear(); $script:cameAt=-1; $script:ledTo=@()
 $script:foreign=0; $seen=[B]::LastInput()
 do{ [Windows.Forms.Application]::DoEvents(); $at=[Environment]::TickCount64-$t; if([B]::LastInput() -ne $seen){ $seen=[B]::LastInput(); if($seen -ne $input0){ $script:foreign++; $line+="$at ms an input that isn't this script's$(if([B]::AltTapped()){', Alt'})" } }; $f=Who; $n=Photo-In (Title)
  if($f -ne $was[0]){ $line+="$at ms in front: $f"; if($f -eq 'Blaze' -and $script:cameAt -lt 0){ $script:cameAt=$at } }; if("$n" -ne $was[1]){ $line+="$at ms photo $n"; $script:ledTo+=$n }; $was=$f,"$n"
  if(-not $pressed -and $at -ge $keyAt){ $pressed=$true; $line+="$([Environment]::TickCount64-$t) ms Right $(Tap-Key @() 0x27)" }else{ Stop-If-Used; Start-Sleep -Milliseconds 6 }
 }while([Environment]::TickCount64-$t -lt $ms)
 $mineFlashed=@($flash.Of|Where-Object{$_ -eq [long]$Main}).Count; if($mineFlashed){ $line+="Blaze's button in the taskbar flashed $mineFlashed times" }; $script:flashed=$mineFlashed; $line -join '; ' }
# Two halves in different colours and the number, so that a picture shows which photo it is.
function Numbered($in,$n){ $null=New-Item -ItemType Directory -Force $in; $f=New-Object Drawing.Font 'Segoe UI',300; foreach($i in 1..$n){ $b=New-Object Drawing.Bitmap 1600,1000; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(40+(($i*67)%180),40+(($i*31)%180),40+(($i*113)%180))); $g.DrawString("$i",$f,[Drawing.Brushes]::White,450,200); $g.Dispose(); $b.Save("$in\shot-$($i.ToString('00')).png"); $b.Dispose() } }
function In-Photo { $r=New-Object B+RECT;[void][B]::GetWindowRect($Main,[ref]$r); [int]($r.L+($r.R-$r.L)*0.75); [int]($r.T+($r.B-$r.T)*0.55) }
function Drag($i,[int]$keyAt){ $n="shot-$($i.ToString('00'))"; $q=@(Name-At $n); if($q.Count -ne 2){ $script:o+="   script: Explorer shows no $n"; return }; $z=@(In-Photo)
 if([B]::At($q[0],$q[1]) -ne $ex -or [B]::At($z[0],$z[1]) -ne $Main){ $script:o+="   script: $n is not free to drag: over its name $([B]::Cls([B]::At($q[0],$q[1]))) at $($q -join ','), over Blaze $([B]::Cls([B]::At($z[0],$z[1]))) at $($z -join ',')"; return }
 # What's left of the search for the name goes now, and not in the middle of the drag.
 foreach($k in 1..3){ [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [Windows.Forms.Application]::DoEvents() }
 $null=[B]::AltTapped(); $r=''; Real { $script:dragged=[B]::RealDrag($q[0],$q[1],$z[0],$z[1],$Main,$env:BF_STOP_ON_INPUT -eq '1') }
 if($dragged -eq 'somebody'){ $script:leaving=$true; throw 'SOMEBODY IS HERE: the drag was called off' }; if($dragged){ $script:o+="   script: while dragging, another window came over Blaze: called off"; return }
 $l=Follow 2500 $keyAt; $script:o+="   $n, Right $keyAt ms after the drop: $l$(if([B]::AltTapped()){'; Alt went down'})"
 $sel=try{ @($view.Document.SelectedItems()|ForEach-Object Name) -join ' ' }catch{'?'}; $end=Photo-In (Title)
 Expect "Blaze is in front after the drop$(if($cameAt -ge 0){", after $cameAt ms"})" ((Who) -eq 'Blaze') "in front: $(Who), flashed $flashed times"
 # A posted Right tells a key that went elsewhere from a photo that has none after it.
 $posted=''; if($end -ne $i+1){ [B]::Key($Main,0x27); Pump 900; $posted="; a posted Right leads to photo $(Photo-In (Title))" }
 Expect "Right right after the drop shows the next photo" ($end -eq $i+1) "dropped photo $i, now photo $end, selected in Explorer: $sel$posted" }
try{
 $shell=New-Object -ComObject Shell.Application; $flash=New-Object Flashes; if(-not $flash.Ready){ $o+='   script: Windows does not tell about the taskbar' }; $area=[Windows.Forms.Screen]::PrimaryScreen.WorkingArea; $form=$null; $ex=$null; $view=$null; $pointer=[B]::Mouse().Split(',')
 Numbered "$c\photos" 12; Numbered "$c\open" 2; $half=[int]($area.Width/2)
 if($Case -in "drop","all"){ Open-Explorer "$c\photos" }
 if($Case -in 'start','all'){ $others=@(Get-Process blazeviewer -EA SilentlyContinue); if($others.Count){ $o+='   another Blaze is running, so the second starts are left out: they would go to it' }else{ $TakesStarts=$true } }
 Start-Bf $(if($Case -eq "side"){"$c\open"}else{"$c\open\shot-01.png"}) $name ($half-20) ($area.Height-60)|ForEach-Object{ $o+=$_ }; [void][B]::SetWindowPos($Main,[IntPtr]::Zero,$area.Left+$half+10,$area.Top+30,$half-20,$area.Height-60,0x14); Raise $Main; Pump 1500
 if($ex){
  $o+=' side by side, Explorer in front'; [void][B]::SetWindowPos($ex,[IntPtr]::Zero,$area.Left+5,$area.Top+30,$half-10,$area.Height-60,0x14); Pump 900
  Raise $Main; Raise $ex; Pump 300
  # Would Windows let just any program bring Blaze forward here? Then the drops below say nothing. A program of its own tries it, because this script sends the
  # mouse's input itself, and for that Windows lets it bring anything forward.
  $go="$BF\$name.go"; $helper=Start-Process (Get-Process -Id $PID).Path -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile','-Command',"Add-Type -Namespace F -Name G -MemberDefinition '[DllImport(\`"user32.dll\`")]public static extern bool SetForegroundWindow(System.IntPtr h);'; [void][F.G]; Set-Content '$go.ready' 1; foreach(`$i in 1..200){ if(Test-Path '$go'){ Set-Content '$go.said' ([F.G]::SetForegroundWindow([IntPtr]$([long]$Main))); break }; Start-Sleep -Milliseconds 50 }"
  if(-not (Until {Test-Path "$go.ready"} 8000)){ $o+='   script: the other program did not start' }; Click-Title $ex; Set-Content $go 1; $null=Until {Test-Path "$go.said"} 3000; Pump 500; $o+="   the other program asked Windows for it, answer: $(Get-Content "$go.said" -EA SilentlyContinue)"; if(-not $helper.HasExited){ $null=$helper.WaitForExit(3000) }; Expect "a program without the right can't bring Blaze forward (Windows holds it back for $([B]::LockTime()) ms)" ((Who) -like 'Explorer*') "in front: $(Who)"
  foreach($d in @(2,0),@(4,150),@(6,500)){ Click-Title $ex; Drag $d[0] $d[1]; Pump 300 }
  $o+=' Explorer maximized, Blaze in front of it'; Click-Title $ex; $null=[B]::ShowWindow($ex,3); Pump 1200; Raise $Main; Pump 500
  foreach($d in @(3,0),@(5,150),@(1,500)){ Click-Title $Main; Drag $d[0] $d[1]; Pump 300 }
  [void][B]::ShowWindow($ex,9); Pump 500; [void][B]::SetWindowPos($ex,[IntPtr]::Zero,$place.L,$place.T,$place.R-$place.L,$place.B-$place.T,0x14); $view.Quit(); $ex=$null; $view=$null; Pump 700 }
 if($Case -in 'dialog','all'){ $o+=' Ctrl+, and Esc with Blaze in front'
  foreach($k in 1..3){ Click-Title $Main; $t=[Environment]::TickCount64; $w=Tap-Key @(0x11) 0xBC; $null=Until {$h=Dialog; $h -and [B]::GetForegroundWindow() -eq $h} 2500; $h=Dialog; $at=[Environment]::TickCount64-$t; Expect "Settings is in front ($at ms, keys $w)" ($h -and [B]::GetForegroundWindow() -eq $h) "a dialog is there: $([bool]$h), in front: $(Who)"
   if($h -and [B]::Front() -eq $P.Id){ $null=Tap-Key @() 0x1B; $gone=Until {-not (Dialog)} 2000; Expect 'Esc closes it' $gone 'it stays open'; Pump 300; Expect 'and Blaze is in front again' ((Who) -eq 'Blaze') "in front: $(Who)" }elseif($h){ [B]::Post($h,0x10,0,0); Pump 500 } } }
 if($Case -in 'side','all'){ $o+=' the side buttons'; Click-Title $Main; if(-not (Until { Find-Bf; $Pane -ne [IntPtr]::Zero -and [B]::IsWindowVisible($Pane) } 5000)){ Pic $Main "$name-nopane"; throw 'the browser pane is not open' }; $z=@(In-Photo)
  function Side($which,$x,$y){ To $x $y; Pump 120; if([B]::At($x,$y) -ne $Main){ throw 'another window is over Blaze' }; Real {[B]::RealSide($which,$true)}; Pump 40; Real {[B]::RealSide($which,$false)}; Pump 900 }
  Go "$c\open"; $null=Until {@(Get-Rows).Count -eq 2} 4000; Go "$c\photos"; $null=Until {@(Get-Rows).Count -eq 12} 4000; $r=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$r); $lx=[int](($r.L+$r.R)/2); $ly=[int](($r.T+$r.B)/2); $a=Photo-In (Title); $n0=@(Get-Rows).Count
  Side 1 $lx $ly; $n1=@(Get-Rows).Count; Side 2 $lx $ly; $n2=@(Get-Rows).Count; Expect 'over the list they go back and forward' ("$n0 $n1 $n2" -eq '12 2 12') "rows before, after Back, after Forward: $n0 $n1 $n2"; Expect 'and the photo stays' ((Photo-In (Title)) -eq $a) "photo $a, then $(Photo-In (Title))"
  Go "$c"; $null=Until {@(Get-Rows)[0] -eq 'open'} 4000; $r=New-Object B+RECT;[void][B]::GetWindowRect((Ctl 1),[ref]$r); $bx=[int](($r.L+$r.R)/2); $by=[int](($r.T+$r.B)/2); $top=@(Get-Rows) -join ' '
  if([B]::At($bx,$by) -ne $Main){ throw 'another window is over the Back button' }; To $bx $by; Pump 150; Tap-Mouse; Pump 60; Tap-Mouse; Pump 1200; $rows=@(Get-Rows); Expect 'two fast clicks on Back go back two steps' ($rows.Count -eq 2 -and $rows[0] -like 'shot-01*') "it was at: $top; now $($rows.Count) rows, the first is $($rows[0]) (12 rows would be one step)"
  $a=Photo-In (Title); if($a -eq 0){ [B]::Key($Main,0x27); Pump 900; $a=Photo-In (Title) }; Side 2 $z[0] $z[1]; $b=Photo-In (Title); Side 1 $z[0] $z[1]; $d=Photo-In (Title); Expect 'over the photo they go to the next and the previous one' ($b -ne $a -and $d -eq $a) "photo $a, after Forward $b, after Back $d" }
 if($TakesStarts){ $o+=' a second start, from a window of the script'
  $r=New-Object B+RECT;[void][B]::GetWindowRect($Main,[ref]$r); $form=New-Object Windows.Forms.Form -Property @{Text='Blaze test';StartPosition='Manual';ShowInTaskbar=$false}; $form.Bounds=New-Object Drawing.Rectangle ($r.L-20),($r.T-20),($r.R-$r.L+40),($r.B-$r.T+40); $script:next=''; $script:second=$null
  $form.Add_DoubleClick({ $script:second=Start-Process $env:BF_EXE -ArgumentList '--windowed','--mute',"`"$($script:next)`"" -NoNewWindow -PassThru })
  $form.TopMost=$true; $form.Show(); $form.TopMost=$false; Pump 600
  # Speech models in the old folder: only a Blaze that stays may move them, not a start that hands its photo over. The new folder mustn't be there yet, or nothing would be moved anyway.
  $old="$BF\prof-$name\BlazeViewer\models"; $new="$BF\prof-$name\BlazeViewer Data\models"; $null=New-Item -ItemType Directory -Force "$old\x"; Set-Content "$old\x\made-up.txt" 'made up'; $fresh=-not (Test-Path $new)
  $mx=[int](($r.L+$r.R)/2); $my=[int](($r.T+$r.B)/2)
  foreach($d in @(9,'behind the window'),@(10,'behind the window'),@(11,'minimized')){ if($d[1] -eq 'minimized'){ [void][B]::ShowWindow($Main,6) }; $form.TopMost=$true; $form.TopMost=$false; Pump 700
   if([B]::At($mx,$my) -ne $form.Handle){ $o+='   script: the window is not over Blaze'; continue }; $script:next="$c\photos\shot-$($d[0].ToString('00')).png"; $script:second=$null; To $mx $my; Tap-Mouse; Pump 900; $null=[B]::AltTapped(); $was=Who
   Tap-Mouse; Pump 60; Tap-Mouse; $l=Follow 3500; $o+="   photo $($d[0]), Blaze $($d[1]), in front before: ${was}: $l$(if([B]::AltTapped()){'; Alt went down'})"
   Expect "Blaze comes to the front$(if($cameAt -ge 0){", after $cameAt ms"})" ((Who) -eq 'Blaze' -and -not [B]::IsIconic($Main) -and [B]::At($mx,$my) -eq $Main) "in front: $(Who), minimized $([B]::IsIconic($Main)), flashed $flashed times"
   Expect 'with the photo' ((Photo-In (Title)) -eq $d[0]) "title: $(Title)"
   if($second -and -not $second.WaitForExit(4000)){ Expect 'the second start ends' $false 'it stays and is ended now'; $second.Kill() } }
  if(-not $fresh){ $o+='   script: the new folder for models was there before, so this says nothing' }elseif(-not $second){ $o+='   script: no second start, so nothing about the models' }else{ Expect 'the models stay in the old folder' ((Test-Path "$old\x\made-up.txt") -and -not (Test-Path $new)) "in the old folder: $(Test-Path "$old\x\made-up.txt"), in the new one: $(Test-Path "$new\x\made-up.txt")" }
  $form.Close(); $form=$null }
}catch{ $where=($_.ScriptStackTrace -split "`n")[0..2] -join ' < '; $o+="STOPPED: $($_.Exception.Message) ($where)" }
finally{ $free=[B]::LastInput() -eq $input0; [B]::LetGo(); if($free){ if($pointer){ [B]::RealMove([int]$pointer[0],[int]$pointer[1]) }; Start-Sleep -Milliseconds 30; Set-Content $mine "$([B]::LastInput()) $person"; $input0=[B]::LastInput() }
 if($ex){ try{ [void][B]::ShowWindow($ex,9); [void][B]::SetWindowPos($ex,[IntPtr]::Zero,$place.L,$place.T,$place.R-$place.L,$place.B-$place.T,0x14); $view.Quit() }catch{ $o+='   script: the Explorer window with the test photos may still be open' } }
 if($form){ $form.Close() }; if($second -and -not $second.HasExited){ $second.Kill() }; if($flash){ $flash.DestroyHandle() }; if($P){ Stop-Bf|ForEach-Object{ $o+=$_ } } }
$o+="$checks checks, $bad wrong"; $o|Set-Content "$BF\$name.txt"; $o
