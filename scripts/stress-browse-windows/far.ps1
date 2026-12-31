# Does the window ever stand still for a folder on another computer? This PC's own share stands in for a quick one, and an address where nobody answers (192.0.2.1,
# which is kept for examples) for one that's gone. After each step: the longest that the window took to answer. BF_STALLS=1 adds what it was doing.
#   -Case share    dialogs: Open, Export and Settings with a folder there    gone: nobody answers, also while Blaze closes
param([ValidateSet('share','dialogs','gone','paste','start')][string]$Case='share',[string]$Nobody='192.0.2.1',[int]$Most=100,[string]$Only='')
. "$PSScriptRoot\common.ps1"
Add-Type 'using System;using System.Diagnostics;using System.Threading;using System.Runtime.InteropServices;
public class Ping{[DllImport("user32.dll")]static extern IntPtr SendMessageTimeoutW(IntPtr h,uint m,IntPtr w,IntPtr l,uint f,uint ms,out IntPtr r);static volatile bool on;static long worst;static object key=new object();
public static void Start(IntPtr h){on=true;new Thread(()=>{while(on){var s=Stopwatch.StartNew();IntPtr r;SendMessageTimeoutW(h,0,IntPtr.Zero,IntPtr.Zero,0,30000,out r);lock(key){worst=Math.Max(worst,s.ElapsedMilliseconds);}Thread.Sleep(4);}}){IsBackground=true}.Start();}
public static long Worst(){lock(key){var w=worst;worst=0;return w;}}public static void Stop(){on=false;}}'
$name="far-$Case-$PID"; $c="$BF\c-$name"; $o=@("== far $Case"); $checks=0; $bad=0
function Expect($what,$ok,$got){ $script:checks++; if($ok){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      $got"; if(-not $P.HasExited){ Pic $Main "$name-wrong$bad" } } }
if(Test-Path $c){ throw "$c is there already" }; $null=New-Item -ItemType Directory "$c\here","$c\there\sub","$c\there\more"
$b=New-Object Drawing.Bitmap 400,300; foreach($i in 1..6){ $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(40*$i,90,160)); $g.Dispose(); $b.Save("$c\there\t$i.png"); if($i -le 2){ $b.Save("$c\here\h$i.png"); $b.Save("$c\there\sub\s$i.png") } }; $b.Dispose()
$net="\\localhost\$($c[0])$"+$c.Substring(2)+'\there'; if($Case -ne 'gone' -and -not (Test-Path $net)){ throw "this account can't open $net" }
function Step($what,[scriptblock]$do,[int]$ms=2500){ $null=[Ping]::Worst(); $t=[Environment]::TickCount64; & $do; while([Environment]::TickCount64-$t -lt $ms){ Stop-If-Used; Start-Sleep -Milliseconds 50 }; $w=[Ping]::Worst(); Expect "${what}: the window answers, $w ms at most" ($w -le $Most) "$w ms" }
# Any other window of Blaze: its own dialogs and Windows' file dialogs.
function Others { @([B]::Tops($P.Id)|Where-Object{ $_ -ne $Main -and [B]::IsWindowVisible($_) -and [B]::Cls($_) -in 'Window Class','#32770' }) }
function Menu-Now($like){ $bar=[B]::Bar($Main); $n=$bar.Keys|Where-Object{$_ -like $like}|Select-Object -First 1; if($n){ [B]::Post($Main,0x111,$bar[$n],0) }else{ $script:o+="   script: no menu item like $like" } }
$kept=$null; $used=$false
try{ if($Case -eq 'start'){ $null=New-Item -ItemType Directory -Force "$BF\prof-$name\BlazeViewer"; Set-Content "$BF\prof-$name\BlazeViewer\settings.toml" "last_folder = '\\$Nobody\bfz\folder'" }; Start-Bf $(if($Case -eq 'dialogs'){$net}else{"$c\here"}) $name 1800 1200|ForEach-Object{ $o+=$_ }; Start-Sleep 2; [Ping]::Start($Main); Start-Sleep -Milliseconds 300
 switch($Case){
  'share'{
   Step 'the address of the share typed' { $null=Open-Address; $e=Ctl 12; [B]::SetText($e,''); Type-In $e $net 8 } 4000
   Step 'going there' { [B]::Key((Ctl 12),0x0D) }; $o+="      rows: $(@(Get-Rows) -join ' ')"; Expect 'the share is listed' ('t1.png' -in @(Get-Rows)) "$(@(Get-Rows))"
   Step 'its folder sub' { Go "$net\sub" }; Step 'back up and a photo' { Go $net; Start-Sleep -Milliseconds 900; $r=RowPt ([array]::IndexOf(@(Get-Rows),'t2.png')); [B]::Click($List,$r[0],$r[1]) }
   Step 'five photos on, fast' { foreach($i in 1..5){ [B]::Key($Main,0x27); Start-Sleep -Milliseconds 60 } }
   Step 'a new folder on the share made by another program' { $null=New-Item -ItemType Directory "$c\there\new" }
   $kept=Keep-Clipboard; $used=$true
   foreach($way in @('copied from the share, pasted here',"$c\here",(1..4|ForEach-Object{"$net\t$_.png"}),$false),@('a folder copied from the share, pasted here',"$c\here",@("$net\sub"),$false),@('copied here, pasted on the share',"$net\more",@("$c\here\h1.png","$c\here\h2.png"),$false),@('cut on the share, pasted here',"$c\here",@("$net\t6.png"),$true)){ Go $way[1]; Start-Sleep 1
    Give-Files $way[2] $way[3]; Start-Sleep -Milliseconds 500; Step "files $($way[0])" { [B]::Click($List,60,400); $null=[B]::Chord($Main,$Main,'C',0x56) } 3000; $o+="      now $(@(Get-Rows).Count) rows: $(@(Get-Rows) -join ' ')" }
  }
  'paste'{   # what's said, and when, as pictures: a folder from here, the same from the share, and a file from where nobody answers
   $kept=Keep-Clipboard; $used=$true; $n=0
   $dead="\\$Nobody\bfz\folder\x.png"; foreach($way in @('a folder from here',"$c\there\sub",4),@('a folder from the share',"$net\more",6),@('a file from the share',"$net\t1.png",4),@('a file from where nobody answers',$dead,50),@('mixed: a folder from the share, then a file from where nobody answers',@("$net\more",$dead),50),@('mixed: a file from where nobody answers, then a folder from the share',@($dead,"$net\sub"),50),@('mixed files: one from the share, one from where nobody answers',@("$net\t1.png",$dead),50)){ if($Only -and $way[0] -notlike $Only){ continue }; $n++; Go "$c\here"; Start-Sleep 1; Remove-Item -Recurse "$c\here\more","$c\here\sub" -EA SilentlyContinue; Start-Sleep -Milliseconds 700; Give-Files @($way[1]) $false; Start-Sleep -Milliseconds 500; $was=@(Get-ChildItem "$c\here"|ForEach-Object Name)
    Step "pasted: $($way[0])" { [B]::Click($List,60,400); Start-Sleep -Milliseconds 200; $null=[B]::Chord($Main,$Main,'C',0x56); foreach($i in 1,2,3){ Start-Sleep -Milliseconds 600; Pic $Main "$name-$n-$i" } } ($way[2]*1000); Pic $Main "$name-$n-end"; $now=@(Get-ChildItem "$c\here"|ForEach-Object Name); $o+="      new on the disk: $(@($now|Where-Object{$_ -notin $was}) -join ' '); rows $(@(Get-Rows) -join ' '); windows of its own $(@(Others).Count)" }
  }
  'dialogs'{
   foreach($d in @('Settings','File>Settings*'),@('Open File','File>Open File*'),@('Open Folder','File>Open Folder*'),@('Export','File>Export*')){ $before=Others
    Step "$($d[0]) opened" { Menu-Now $d[1] } 3500; $w=@(Others|Where-Object{$_ -notin $before})[0]; if($w){ $o+="      a window '$([B]::Text($w))' of class $([B]::Cls($w))"; Pic $w "$name-$($d[0] -replace ' ')" }else{ Pic $Main "$name-$($d[0] -replace ' ')"; $o+='      no window of its own' }
    if($d[0] -eq 'Export'){ $b4=Others; Step 'the button Export' { $x,$y=In-Picture 1610 1082; foreach($t in 1..3){ [B]::Tap($Main,$x,$y); if(Wait-Until {@(Others|Where-Object{$_ -notin $script:b4}).Count} 1000){ break } } } 3500; $w=@(Others|Where-Object{$_ -notin $b4})[0]; if($w){ $o+="      a window '$([B]::Text($w))' of class $([B]::Cls($w))"; Pic $w "$name-save" }else{ Pic $Main "$name-save"; $o+='      no save dialog' } }
    Step "$($d[0]) closed with Esc" { $to=if($w){$w}else{$Main}; if($w -and [B]::Cls($w) -eq '#32770'){ [B]::Post($w,0x111,2,0) }else{ [B]::Key($to,0x1B) } } 1500; if($P.HasExited){ $o+='      Blaze closed'; break }; Expect "$($d[0]) is gone" (-not @(Others|Where-Object{$_ -notin $before}).Count) 'a window stays' }
  }
  'start'{   # the Open dialogs, when the folder they'd begin in is where nobody answers (it's in the profile as the last one)
   foreach($d in @('Open File','File>Open File*'),@('Open Folder','File>Open Folder*')){ $before=Others; $t0=[Environment]::TickCount64; Step "$($d[0]), last folder gone" { Menu-Now $d[1]; $null=Wait-Until {@(Others|Where-Object{$_ -notin $before}).Count} 30000; $script:o+="      the dialog is there after $([Environment]::TickCount64-$t0) ms" } 4000; $w=@(Others|Where-Object{$_ -notin $before})[0]; if($w){ Pic $w "$name-$($d[0] -replace ' ')"; [B]::Post($w,0x111,2,0); Start-Sleep 1 } }
  }
  'gone'{ $far="\\$Nobody\bfz\folder"
   Step 'the address typed, nobody answers there' { $null=Open-Address; $e=Ctl 12; [B]::SetText($e,''); Type-In $e $far 15 } 5000
   Step 'Return' { [B]::Key((Ctl 12),0x0D) } 3000; Pic $Main "$name-wait"; $o+="      rows: $(@(Get-Rows).Count), address $(Address)"
   Step 'meanwhile to a folder here' { Go "$c\there" } 3000; $o+="      rows: $(@(Get-Rows) -join ' ')"; Expect 'the folder here is listed' ('t1.png' -in @(Get-Rows)) "$(@(Get-Rows))"
   Step 'a photo there' { $r=RowPt ([array]::IndexOf(@(Get-Rows),'t3.png')); [B]::Click($List,$r[0],$r[1]) }
   Step 'there again, waiting for the answer' { Go $far } 25000; Pic $Main "$name-after"; $o+="      rows: $(@(Get-Rows).Count), address $(Address)"
   $kept=Keep-Clipboard; $used=$true; Go "$c\here"; Start-Sleep 1; Give-Files @("$far\x.png") $false; Step 'a file copied from there, pasted here' { [B]::Click($List,60,400); $null=[B]::Chord($Main,$Main,'C',0x56) } 6000; Pic $Main "$name-paste"; $o+="      rows: $(@(Get-Rows) -join ' ')"
   Step 'once more there, and at once closed' { Go $far } 700 } }
}catch{ $o+="   script: $(($_.ScriptStackTrace -split "`n")[0]) $_" }finally{ [Ping]::Stop(); if($used){ Put-Back $kept }; if($P){ $t=[Environment]::TickCount64; Stop-Bf|ForEach-Object{ $o+=$_ } }; $o+="$checks checks, $bad wrong"; $o|Set-Content "$BF\$name.txt"; $o; "pictures: $name-*" }
