# What a screen reader gets of the panels that Blaze draws itself (#416, #427), through UI Automation and without Narrator: is a panel there without anybody touching the mouse, and does everything in it have words?
#   -File: what to open    -Panel: the command that opens the panel, as in the menu bar ("View>Show Detailed Info*", "*>Transcript*")    -Words: texts that have to be in it, with | between them
#   -Late: the first question comes only when the panel is open already, as when somebody starts Narrator then
#   -Lines: the lines of a transcript: is each one a button with words and a time, does pressing one go there, do new ones come when the wheel turns, and does the search field work?
param([Parameter(Mandatory)][string]$File,[string]$Panel='View>Show Detailed Info*',[string]$Words='',[switch]$Late,[switch]$Lines)
. "$PSScriptRoot\common.ps1"; . "$PSScriptRoot\real.ps1"
$name="panels-read-$PID"; $bad=0; $clock=[Diagnostics.Stopwatch]::StartNew(); Add-Type -TypeDefinition (Get-Content "$PSScriptRoot\uia.cs" -Raw)
function Note($t){ [Console]::WriteLine($t); Add-Content "$BF\$name.log" "$([int]$clock.ElapsedMilliseconds) $t" }
function Expect($what,$ok,$got){ if($ok){ Note "   right: $what ($got)" }else{ $script:bad++; Note "   WRONG: $what`n      $got" } }
function All-Of { @([Uia]::Below($Main)|ForEach-Object{ $s=$_; [pscustomobject]@{ E=$s; Kind=$s.Kind; Name=$s.Name; Help=[Uia]::Words($s,30159); At=$s.At; Id=[Uia]::Id($s) } }) }
function Where-Is($x){ $o=[B]::Inside($Main); "$($x.Kind) at $([int]$x.At[0]-$o[0]),$([int]$x.At[1]-$o[1]), $([int]$x.At[2])x$([int]$x.At[3])" }
function Say($l){ (@($l|Where-Object Name|ForEach-Object{"$($_.Kind) '$($_.Name)'$(if($_.Help){" [$($_.Help)]"})"}|Select-Object -First 40) -join ', ')+"; without words: "+(@($l|Where-Object{-not $_.Name}|Group-Object Kind|ForEach-Object{"$($_.Count) $($_.Name)"}) -join ', ') }
function New-Ones { @(All-Of|Where-Object{ $_.Id -notin $script:before }) }
function Press-It($x){ [Uia]::Press($x.E) }
# A line says its time, and the one that's sung or spoken "now" as well.
function Lines-Now { @(New-Ones|Where-Object{ $_.Kind -eq 'button' -and "$($_.Help) $($_.Name)" -match '\b\d+:\d\d\b' }) }
function On-Now { @(Lines-Now|Where-Object{ $_.Help -match '\bnow\b' }) }
try{ Note "== panels-read, $([IO.Path]::GetExtension($File))$(if($Late){', the reader comes late'})"; Start-Bf $File $name 1900 1200|ForEach-Object{ Note "   $_" }; if([B]::IsWindowVisible($Pane)){ $null=Cmd 'View>Browse' }; Raise $Main; Click-Title $Main; Pump 600; $before=if($Late){ @() }else{ @(All-Of|ForEach-Object Id) }; $said=Cmd $Panel; Note "   $said"; if($said -like 'no menu item*'){ throw $said }; Pump 800
 # Late: the window's own buttons and menus are there at the first question, the panels a moment later at best.
 $q0=All-Of; if($Late){ $before=@($q0|ForEach-Object Id) }; Pump 2500; $a=New-Ones; $all=if($Late){ @(All-Of|Where-Object{ $_.Kind -eq 'tab item' }) }else{ $a }; Expect 'the panel is there 2.5 s after the first question, with no input' ($all.Count -gt 1) "$($a.Count) more things than before, tabs: $(@(All-Of|Where-Object{$_.Kind -eq 'tab item'}|ForEach-Object Name) -join ', ')"
 if($Late){ $before=@(All-Of|Where-Object{ $_.Kind -in 'menu item','title bar','menu bar' }|ForEach-Object Id) }
 $i=[B]::Inside($Main); To ($i[0]+1300) ($i[1]+500); Pump 200; To ($i[0]+1500) ($i[1]+420); Pump 900; $c=New-Ones; Note "   after the mouse has moved over it: $(Say $c)"; Pic $Main $name
 foreach($w in @($Words -split '\|'|Where-Object{$_})){ Expect "'$w' can be read" ([bool]@($c|Where-Object{$_.Name -like "*$w*"}).Count) "$($c.Count) things in the panel" }
 $no=@($c|Where-Object{ $_.Kind -in 'edit','slider','button','check box','combo box' -and -not $_.Name }); Expect 'every field, button and slider has a name' (-not $no.Count) "without: $(@($no|ForEach-Object{ Where-Is $_ }) -join '; ')"
 $mute=@($c|Where-Object{ -not $_.Name -and $_.Kind -in "custom","pane" }); if($mute.Count){ Note "   areas without a name: $(@($mute|ForEach-Object{ Where-Is $_ }) -join "; ")" }
 if($Lines){ $l=Lines-Now; Note "   lines: $(@($l|ForEach-Object{"'$($_.Name)' [$($_.Help)]"}) -join ', ')"; Expect 'the lines are buttons with a time' ($l.Count -gt 2) "$($l.Count)"
  foreach($how in 'stopped','playing'){ if($how -eq 'playing'){ Click-Title $Main; Pump 200; [B]::Key($Main,0x50); Pump 1200 }
   foreach($k in 2,1){ if($l.Count -le $k){ continue }; foreach($by in 'the screen reader','the mouse'){ $w=Lines-Now|Where-Object Name -eq $l[$k].Name|Select-Object -First 1; if(-not $w){ Note "   line $k isn't in view any more"; continue }; if($by -eq 'the mouse'){ To ([int]($w.At[0]+30)) ([int]($w.At[1]+18)); Pump 150; Tap-Mouse }else{ Press-It $w }; Pump 900; $n=On-Now; Expect "$how, line $k ($($w.Help)) pressed by ${by}: it's the one that is on now" ($n.Count -eq 1 -and $n[0].Name -eq $w.Name) "now: $(@($n|ForEach-Object{"[$($_.Help)]"}) -join ', ')" } } }
  $old=@(Lines-Now|ForEach-Object Name); $r=$l[1].At; To ([int]($r[0]+$r[2]/2)) ([int]($r[1]+$r[3]/2)); Pump 200; foreach($k in 1..4){ Turn-Wheel -120; Pump 120 }; Pump 700; $now=@(Lines-Now|ForEach-Object Name); Note "   after the wheel: $($now -join ' | ')"; Note "   new ones: $(@($now|Where-Object{$_ -notin $old}).Count), gone: $(@($old|Where-Object{$_ -notin $now}).Count)"
  $f=@(New-Ones|Where-Object Kind -eq 'edit')|Select-Object -First 1; if($f){ [Uia]::Focus($f.E); Pump 400; $q=($l[2].Name -split '\W+'|Sort-Object Length -Descending|Select-Object -First 1); foreach($ch in $q.ToCharArray()){ [B]::Post($Main,0x102,[int]$ch,1); Pump 40 }; Pump 800; $s=New-Ones; Note "   '$q' typed into '$($f.Name)': $(Say @($s|Where-Object{ $_.Kind -ne 'custom' }))"; Pic $Main "$name-search"; $no=@($s|Where-Object{ $_.Kind -in 'edit','slider','button' -and -not $_.Name }); Expect 'also with something found everything has a name' (-not $no.Count) "without: $(@($no|ForEach-Object{ Where-Is $_ }) -join '; ')" } }
}catch{ $bad++; Note "   SCRIPT BROKEN: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" }finally{ if($P){ Stop-Bf|ForEach-Object{ Note "   $_" } }; Note "$bad wrong" }
