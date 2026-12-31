# The sidebar with thousands of folders, while another program makes, deletes and renames some, and somebody clicks, folds,
# renames and climbs in it. After each step its rows must be the folders on the disk, in Explorer's order, none twice, and
# each row must carry its own place, because a click goes by that number.
# Blaze watches only the listed folder and those open in the list. So the big folder's rows are compared with the disk while
# it's the one listed, and always once it's listed again.
#   -Case look: a few steps on purpose, with times    stay: scrolled to the middle, others come and go    fold: the arrow    clicks: how long the window is busy after a click, near and far (-Names f14,f7000: those)    random: -Seed, -Seconds
param([ValidateSet('look','random','clicks','fold','stay')][string]$Case='random',[int]$Seed=1,[int]$Folders=7000,[int]$Seconds=45,[string]$Names="")
. "$PSScriptRoot\common.ps1"
Add-Type 'using System;using System.Collections.Generic;using System.Diagnostics;using System.Threading;using System.Runtime.InteropServices;
public class Ping{[DllImport("user32.dll")]static extern IntPtr SendMessageTimeoutW(IntPtr h,uint m,IntPtr w,IntPtr l,uint f,uint ms,out IntPtr r);static volatile bool on;static long worst;static object key=new object();
public static void Start(IntPtr h){on=true;new Thread(()=>{while(on){var s=Stopwatch.StartNew();IntPtr r;SendMessageTimeoutW(h,0,IntPtr.Zero,IntPtr.Zero,0,20000,out r);lock(key){worst=Math.Max(worst,s.ElapsedMilliseconds);}Thread.Sleep(4);}}){IsBackground=true}.Start();}
public static long Worst(){lock(key){var w=worst;worst=0;return w;}}public static void Stop(){on=false;}}'
$c="$BF\c-sidebar-$Case-$PID"; $many="$c\bftop\bfin\bfmany"; $Dice=New-Object Random $Seed; $o=@("== sidebar $Case, $Folders folders, seed $Seed"); $bad=0; $checks=0; $script:next=0; $script:strict=$true; $script:clicked=@()
[void][IO.Directory]::CreateDirectory($many); foreach($n in 1..$Folders){ [void][IO.Directory]::CreateDirectory("$many\f$n") }; foreach($n in 1..12){ [void][IO.Directory]::CreateDirectory("$c\bftop\bfin\g$n\deep") }
foreach($n in 1..[int]($Folders/7)){ [void][IO.Directory]::CreateDirectory("$many\f$($n*7)\in$n") }
function On-Disk { $l=[Collections.Generic.List[string]]::new(); foreach($p in [IO.Directory]::EnumerateDirectories($many)){$l.Add([IO.Path]::GetFileName($p))}; $l.Sort([Comparison[string]]{param($a,$b) [B]::StrCmpLogicalW($a,$b)}); ,$l }
function All-Rows { ,[B]::Walk($Tree,30000) }
# What's wrong with the rows now, or nothing.
function Wrong { $all=All-Rows; for($i=0;$i -lt $all.Count;$i++){ if($all[$i].Place -ne $i){ return "row $i, '$($all[$i].Name)', carries place $($all[$i].Place)" } }
 $at=-1; for($i=0;$i -lt $all.Count;$i++){ if($all[$i].Name -ceq 'bfmany'){ if($at -ge 0){return 'bfmany is there twice'}; $at=$i } }; if($at -lt 0){$script:shown='bfmany not shown'; return ''}
 $have=[Collections.Generic.List[string]]::new(); for($i=$at+1;$i -lt $all.Count -and $all[$i].Depth -gt $all[$at].Depth;$i++){ if($all[$i].Depth -eq $all[$at].Depth+1){$have.Add($all[$i].Name)} }
 $script:shown="$($have.Count) under bfmany, of $($all.Count) rows, open $($all[$at].Open)"; if(-not $all[$at].Open -and $have.Count -eq 0){return ''}
 $twice=[Collections.Generic.HashSet[string]]::new($have); if($twice.Count -ne $have.Count){return 'a folder is there twice'}; if(-not $script:strict){return ''}
 $want=On-Disk; if($have.Count -ne $want.Count){ $x=[Collections.Generic.HashSet[string]]::new($want); $y=[Collections.Generic.HashSet[string]]::new($have); $extra=@($have|Where-Object{-not $x.Contains($_)}|Select-Object -First 4); $less=@($want|Where-Object{-not $y.Contains($_)}|Select-Object -First 4); return "$($have.Count) rows for $($want.Count) folders; not on the disk: $($extra -join ', '); not shown: $($less -join ', ')$(if($y.Count -ne $have.Count){'; some twice'})" }
 for($i=0;$i -lt $want.Count;$i++){ if($have[$i] -cne $want[$i]){ return "row $i is '$($have[$i])', should be '$($want[$i])'" } }; '' }
function Check($what,[int]$most=8000){ $script:checks++; $t=[Environment]::TickCount64; $w='?'; while(([Environment]::TickCount64-$t) -lt $most){ $w=Wrong; if(-not $w){break}; Start-Sleep -Milliseconds 150 }; if($w){ $script:bad++; $script:o+="   ${what}: WRONG after $most ms: $w"; Pic $Main "sidebar-bad-$Seed-$checks" }elseif($Case -eq 'look'){ $script:o+="   ${what}: right after $([Environment]::TickCount64-$t) ms at most; $shown; slowest answer $([Ping]::Worst()) ms" }; -not $w }
function Mk([string]$name){ [void][IO.Directory]::CreateDirectory("$many\$name") }
function Any-Folder { $l=On-Disk; $l[$Dice.Next($l.Count)] }
function Into-Sight($row){ $null=[B]::Send($Tree,0x1114,0,$row.H); Start-Sleep -Milliseconds 60 }
function Path-Now { Address }
# The names of the rows drawn as the current folder: their colour at the left edge isn't that of most rows.
function Lit { $rows=@([B]::InSight($Tree)); if($rows.Count -lt 4){return}; $col=[B]::Column($Tree,3,[int[]]@($rows|ForEach-Object Y)); $most=($col|Group-Object|Sort-Object Count -Descending|Select-Object -First 1).Group[0]; for($i=0;$i -lt $rows.Count;$i++){ if($col[$i] -ne $most){$rows[$i].Name} } }
# What's wrong with the row of the folder just clicked: it alone is drawn as the current one, it has an arrow and is open if it has folders, and those are under it.
function After-Click($name,$under){ $lit=@(Lit); if($lit.Count -ne 1 -or $lit[0] -cne $name){ return "clicked '$name', drawn as the current folder: [$($lit -join ', ')]" }
 $all=All-Rows; $at=-1; for($i=0;$i -lt $all.Count;$i++){ if($all[$i].Name -ceq $name){$at=$i; break} }; if($at -lt 0){return "'$name' has no row after the click"}
 $kids=@([IO.Directory]::GetDirectories("$under\$name")|ForEach-Object{[IO.Path]::GetFileName($_)}|Sort-Object); $have=@(for($i=$at+1;$i -lt $all.Count -and $all[$i].Depth -gt $all[$at].Depth;$i++){ if($all[$i].Depth -eq $all[$at].Depth+1){$all[$i].Name} })
 $script:clicked+=@("$($kids.Count)"); if([bool]$all[$at].Kids -ne [bool]$kids.Count){return "'$name' has $($kids.Count) folders, and its arrow is $([bool]$all[$at].Kids)"}; if($kids.Count -and -not $all[$at].Open){return "'$name' has $($kids.Count) folders and isn't open"}
 if((@($have|Sort-Object) -join '|') -cne ($kids -join '|')){return "under '$name': [$($have -join ', ')], on the disk: [$($kids -join ', ')]"}; '' }
# A click on the name of a row that is in sight; the address must be that folder.
function Click-Row($name,$under=$many){ $r=[B]::InSight($Tree)|Where-Object Name -ceq $name|Select-Object -First 1; if(-not $r){return "no row $name in sight"}; [B]::Click($Tree,$r.X+6,$r.Y); Start-Sleep -Milliseconds 700; $path=Path-Now; if($path -ceq "$under\$name"){After-Click $name $under}else{"clicked '$name', and Browse shows '$path'"} }
function Rename-Row($name,$to,[scriptblock]$meanwhile){ $r=[B]::InSight($Tree)|Where-Object Name -ceq $name|Select-Object -First 1; if(-not $r){return "no row $name in sight"}
 [B]::Post($Tree,0x204,2,[B]::XY($r.X+6,$r.Y)); [B]::Post($Tree,0x205,0,[B]::XY($r.X+6,$r.Y)); $m=Menu-Pick 'Rename*'; if(-not (Wait-Until {(Field $Tree) -ne [IntPtr]::Zero} 2000)){return "no field ($m)"}
 $f=Field $Tree; if([B]::Text($f) -cne $name){return "the field has '$([B]::Text($f))' and not '$name'"}; [B]::SetText($f,$to); $null=[B]::Send($f,0xB1,$to.Length,$to.Length); if($meanwhile){ & $meanwhile; Start-Sleep -Milliseconds 1800 }
 $f=Field $Tree; if($f -eq [IntPtr]::Zero){return 'the field closed'}; if([B]::Text($f) -cne $to){return "the text became '$([B]::Text($f))'"}; [B]::Key($f,0x0D); Start-Sleep -Milliseconds 700
 if((Test-Path "$many\$to") -and -not (Test-Path "$many\$name")){''}else{"not renamed: $name there $(Test-Path "$many\$name"), $to there $(Test-Path "$many\$to")"} }
function Say($what,$w){ $script:checks++; if($w){$script:bad++; $script:o+="   ${what}: WRONG: $w"; Pic $Main "sidebar-bad-$Seed-$checks"}elseif($Case -eq 'look'){$script:o+="   ${what}: right; slowest answer $([Ping]::Worst()) ms"} }
try{
 Start-Bf "$c\bftop\bfin" "sidebar-$Case-$PID" 1700 1500; Start-Sleep 2; [Ping]::Start($Main); $null=Check 'at first'
 $far="f$([int]($Folders*4/7))"; $name="f$([int]($Folders*5/7)+1)"
 if($Case -eq 'look'){ $o+="   rows: $(@((All-Rows)|Select-Object -First 40|ForEach-Object{"$('.'*$_.Depth)$($_.Name)$(if($_.Open){'*'}elseif($_.Kids){'+'})"}) -join ' | ')"
  $null=[Ping]::Worst(); Go $many; Start-Sleep 1; $null=Check 'opened the big folder'; Pic $Main 'sidebar-many'
  Mk 'f3500a'; $null=Check 'one folder made in the middle'; [IO.Directory]::Delete("$many\f3500a"); $null=Check 'and deleted'
  Mk 'a first'; Mk 'z last'; $null=Check 'one made at each end'; [IO.Directory]::Delete("$many\a first"); [IO.Directory]::Delete("$many\z last"); $null=Check 'and deleted'
  [IO.Directory]::Move("$many\f10","$many\zz ten"); $null=Check 'the tenth renamed to be the last'; 1..200|ForEach-Object{ Mk "f$($_*30) new" }; $null=Check '200 made all over'
  $x=(All-Rows)|Where-Object Name -ceq $far|Select-Object -First 1; Into-Sight $x; Say "click on $far" (Click-Row $far); $null=Check 'after the click'; Go $many; Start-Sleep 1; $null=Check 'back'
  $x=(All-Rows)|Where-Object Name -ceq $name|Select-Object -First 1; Into-Sight $x; Say "rename $name, others come and go meanwhile" (Rename-Row $name "$name mine" { Mk "f$([int]($Folders*5/7)-1) x"; Mk "b first"; [IO.Directory]::Delete("$many\f$([int]($Folders*5/7)+3)") }); $null=Check 'after the rename'
  Go "$c\bftop\bfin"; Start-Sleep 1; $null=Check 'one up'; $o+="   rows: $(@((All-Rows)|Where-Object{$_.Name -notmatch '^f\d|^z|^b first'}|Select-Object -First 40|ForEach-Object{"$('.'*$_.Depth)$($_.Name)$(if($_.Open){'*'}elseif($_.Kids){'+'})"}) -join ' | ')"; Pic $Main 'sidebar-up' }
 if($Case -eq 'clicks'){
  Write-Host "$(Get-Date -Format 'HH:mm:ss') begins";   Go $many; Start-Sleep 3; [Ping]::Stop(); Start-Sleep 1; $P.Refresh(); $c0=$P.TotalProcessorTime; Start-Sleep 5; $P.Refresh(); $o+="   the big folder listed, nothing going on: $([int]($P.TotalProcessorTime-$c0).TotalMilliseconds) ms of processor in 5 s"; [Ping]::Start($Main); $was='bfmany'
  foreach($n in $(if($Names){$Names -split ","}else{'f10','f11','f12',"f$($Folders-10)","f$($Folders-9)",'f10',"f$([int]($Folders/2))",'f10','f14','f21',"f$([Math]::Floor($Folders/7)*7)",'f14'})){ $x=[B]::Find($Tree,$n); Into-Sight $x; Start-Sleep -Milliseconds 400; $null=[Ping]::Worst(); $r=[B]::InSight($Tree)|Where-Object Name -ceq $n|Select-Object -First 1; [B]::Click($Tree,$r.X+6,$r.Y); Start-Sleep -Milliseconds 1500; $w=[Ping]::Worst(); $path=Path-Now; Write-Host "$(Get-Date -Format 'HH:mm:ss') $n at $(if($r){"$($r.X),$($r.Y)"}else{'NOT IN SIGHT'})"; $o+="   from $was to ${n}: busy for $w ms$(if($path -cne "$many\$n"){", WRONG: Browse shows $path"})$($x=After-Click $n $many; if($x){$script:bad++; ", WRONG: $x"})"; $was=$n; Start-Sleep -Milliseconds 300 }
  Go "$c\bftop\bfin"; Start-Sleep 1; $null=[Ping]::Worst(); foreach($n in 'g3','g9'){ $r=[B]::InSight($Tree)|Where-Object Name -ceq $n|Select-Object -First 1; if($r){ [B]::Click($Tree,$r.X+6,$r.Y); Start-Sleep -Milliseconds 1200; $o+="   a small folder beside it, ${n}: busy for $([Ping]::Worst()) ms" } } }
 if($Case -eq 'fold'){   # folding and unfolding with the arrow: the row must say so too, because its arrow is drawn from that
  function Row-Named($n){ $x=[B]::Find($Tree,$n); if($x){Into-Sight $x}; [B]::InSight($Tree)|Where-Object Name -ceq $n|Select-Object -First 1 }
  function Under($n){ $all=All-Rows; $k=0; for($i=0;$i -lt $all.Count;$i++){ if($all[$i].Name -ceq $n){ for($j=$i+1;$j -lt $all.Count -and $all[$j].Depth -gt $all[$i].Depth;$j++){ if($all[$j].Depth -eq $all[$i].Depth+1){$k++} }; return "$k rows under it, $(if($all[$i].Open){'open'}else{'folded'})$(if(-not $all[$i].Kids){', no arrow'})" } }; 'no row' }
  function Fold($n){ $x=Row-Named $n; for($i=$x.X;$i -gt 0;$i-=3){ if([B]::HitAt($Tree,$i,$x.Y) -eq 16){ [B]::Click($Tree,$i,$x.Y); break } }; Start-Sleep -Milliseconds 900 }
  $null=[B]::Send($Tree,0x112C,0x40,0)   # the arrows always, not only under the mouse, so that the pictures have them
  Go $many; Start-Sleep 1; $r=Row-Named 'f14'; [B]::Click($Tree,$r.X+6,$r.Y); Start-Sleep 1
  foreach($n in 'f14','bfmany'){ $o+="   ${n} at first: $(Under $n)"; foreach($i in 1..4){ $before=Under $n; Fold $n; $now=Under $n; $wrong=($now -match '^0 rows' -and $now -match 'open') -or ($now -notmatch '^0 rows' -and $now -match 'folded') -or ($now -ceq $before); $checks++; if($wrong){$bad++}; $o+="   ${n}, arrow click ${i}: $now$(if($wrong){'   WRONG'})"; $null=Row-Named $n; Pic $Main "fold-$n-$i" } } }
 if($Case -eq 'stay'){   # scrolled to the middle of the big folder: the rows in sight stay while others come and go, near and far
  Go $many; Start-Sleep 1; $mid="f$([int]($Folders/2))"; $x=[B]::Find($Tree,$mid); $null=[B]::Send($Tree,0x110B,5,$x.H); Start-Sleep -Milliseconds 300; function Top-Row { $l=[B]::InSight($Tree); "$($l[0].Name)" }
  $o+="   at the top of the sidebar: $(Top-Row)"
  foreach($s in @(('a folder far below',{Mk 'zzz1'}),('a folder far above',{Mk 'a1'}),('one of each',{Mk 'a2'; Mk 'zzz2'}),('the one far above deleted',{[IO.Directory]::Delete("$many\a1")}),('ten far above',{1..10|ForEach-Object{Mk "b$_"}}),('those ten deleted',{1..10|ForEach-Object{[IO.Directory]::Delete("$many\b$_")}}),('the other far above deleted',{[IO.Directory]::Delete("$many\a2")}),('150 more',{1..150|ForEach-Object{Mk "m$_"}}),('those deleted',{1..150|ForEach-Object{[IO.Directory]::Delete("$many\m$_")}}),('ten far above, deleted by the shell',{ Add-Type -AssemblyName Microsoft.VisualBasic; 11..20|ForEach-Object{ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory("$many\f$_",'OnlyErrorDialogs','DeletePermanently') } }),('300 far above, deleted by the shell at once',{ foreach($i in 21..320){ [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteDirectory("$many\f$i",'OnlyErrorDialogs','DeletePermanently') } }),('a far one gets a folder',{[void][IO.Directory]::CreateDirectory("$many\f1\new")}))){
   $before=Top-Row; & $s[1]; $null=Check "after $($s[0])"; Start-Sleep -Milliseconds 300; $now=Top-Row; $checks++; if($now -cne $before){$bad++}; $o+="   $($s[0]): $now at the top$(if($now -cne $before){", WRONG, was $before"})" }
  $r=@([B]::InSight($Tree))[3]; $before=Top-Row; [B]::Click($Tree,$r.X+6,$r.Y); Start-Sleep 1; $now=Top-Row; $checks++; if($now -cne $before){$bad++}; $o+="   a click on $($r.Name) in sight: $now at the top$(if($now -cne $before){", WRONG, was $before"})" }
 if($Case -eq 'random'){
  Go $many; Start-Sleep 1; $null=Check 'opened the big folder'; $null=[Ping]::Worst(); $count=@{}; $slow=0; $end=[Environment]::TickCount64+1000*$Seconds; $last=@()
  function New-Name { $script:next++; $n=$Dice.Next(1,$Folders); ("f$n new$next","F$n Big$next","b$next","zz$next","f$n é$next",("f$n "+[char]::ConvertFromUtf32(0x1F30A)+$next),"$next")[$Dice.Next(7)] }
  function Change-Some([string[]]$keep=@()){ $l=On-Disk; $what=$Dice.Next(6); foreach($i in 1..$Dice.Next(1,5)){ $x=$l[$Dice.Next($l.Count)]; if($x -in $keep -or -not [IO.Directory]::Exists("$many\$x")){continue}
    switch($what){ 0{Mk (New-Name)} 1{[IO.Directory]::Delete("$many\$x",$true)} 2{[IO.Directory]::Move("$many\$x","$many\$(New-Name)")} 3{Mk "a$($script:next++)"; Mk "zzz$next"} 4{[void][IO.Directory]::CreateDirectory("$many\$x\sub$next"); $script:next++} 5{foreach($q in [IO.Directory]::GetDirectories("$many\$x")){[IO.Directory]::Delete($q,$true)}} } } }
  while([Environment]::TickCount64 -lt $end -and $bad -lt 4){ if($P.HasExited){$o+="BLAZE IS GONE, code 0x{0:X8}, last: $($last -join ' ')" -f $P.ExitCode; $bad++; break}
   $act=('change','change','change','burst','click','click','rename','rename','arrow','scroll','go','up','up','up','arrow','arrow')[$Dice.Next(16)]; $count[$act]++; $last=@($last+$act|Select-Object -Last 8)
   $disk=On-Disk; $here=[Collections.Generic.HashSet[string]]::new($disk); $sight=@([B]::InSight($Tree)|Where-Object{$here.Contains($_.Name)})
   switch($act){
    'change'{ Change-Some }
    'burst'{ if($Dice.Next(2)){ 1..150|ForEach-Object{ Mk (New-Name) } }else{ 1..150|ForEach-Object{ $x=$disk[$Dice.Next($disk.Count)]; if([IO.Directory]::Exists("$many\$x")){[IO.Directory]::Delete("$many\$x",$true)} } } }
    'click'{ if($sight.Count){ if($Dice.Next(3) -eq 0){ $x=[B]::Find($Tree,$disk[$Dice.Next($disk.Count)]); if($x){Into-Sight $x; $sight=@($x)} }; Say "click, after $($last -join ' ')" (Click-Row $sight[$Dice.Next($sight.Count)].Name) } }
    'rename'{ if($sight.Count){ $x=$sight[$Dice.Next($sight.Count)].Name; $to=New-Name; Say "rename '$x' to '$to', after $($last -join ' ')" (Rename-Row $x $to { Change-Some $x }) } }
    'arrow'{ if($Dice.Next(2)){ $x=[B]::Find($Tree,'bfmany'); if($x){Into-Sight $x} }; $x=[B]::InSight($Tree)|Where-Object{$_.Name -ceq 'bfmany' -or ($here.Contains($_.Name) -and $_.Kids)}|Select-Object -First 1; if($x){ for($i=$x.X;$i -gt 0;$i-=3){ if([B]::HitAt($Tree,$i,$x.Y) -eq 16){ [B]::Click($Tree,$i,$x.Y); $count['arrow done']++; break } } } }
    'scroll'{ $null=[B]::Send($Tree,0x115,(2,3,6,7)[$Dice.Next(4)],0) }
    'go'{ $to=("$many","$many","$c\bftop\bfin","$c\bftop","$many\$($disk[$Dice.Next($disk.Count)])")[$Dice.Next(5)]; Go $to }
    'up'{ $null=[B]::Send($Tree,0x115,6,0); foreach($page in 1..3){ if([B]::InSight($Tree)|Where-Object{$_.Name -match '^\u2191'}){break}; $null=[B]::Send($Tree,0x115,3,0) }; $x=[B]::InSight($Tree)|Where-Object{$_.Name -match '^\u2191\s+(bfin|bftop|c-sidebar.*)$'}|Select-Object -First 1; if($x){ [B]::Click($Tree,$x.X+6,$x.Y); $count['up done']++ } } }
   if($act -in 'click','up'){ $script:strict=$false }; if($act -eq 'go'){ $script:strict=$to -ceq $many }elseif(-not $strict -and $Dice.Next(2)){ Go $many; $script:strict=$true; $act='back'; $last=@($last+$act|Select-Object -Last 8) }
   Start-Sleep -Milliseconds $Dice.Next(20,400); $null=Check "after $($last -join ' ')"; $w=[Ping]::Worst(); if($w -gt $slow){$slow=$w; $slowest="$w ms after $($last[-1])"} }
  $o+="   $(@($count.GetEnumerator()|Sort-Object Name|ForEach-Object{"$($_.Name) $($_.Value)"}) -join ', '); slowest answer $slowest; clicked folders with folders in them: $(@($clicked|Where-Object{$_ -ne '0'}).Count) of $($clicked.Count); at the end $shown" }
}catch{$o+="script: line $($_.InvocationInfo.ScriptLineNumber) $_"}
finally{ [Ping]::Stop(); if($P){$o+=(Stop-Bf) -join ' '}; $o+="$checks checks, $bad WRONG"; $o -join "`n"; [IO.Directory]::Delete("\\?\$c",$true) }
