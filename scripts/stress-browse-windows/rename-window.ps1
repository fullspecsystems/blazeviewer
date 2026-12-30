# Random use of the window that renames several files at once, while (-Outside) another program moves some of them away.
# Nothing may be lost: every made-up file has its own content, and all of it must still be there at the end, whatever the names.
# Never: a right-click or Ctrl+C in the window's list, which copy names to the clipboard.
param([int]$Seed=1,[int]$Seconds=35,[switch]$Regex,[switch]$Outside,[switch]$Look)
. "$PSScriptRoot\common.ps1"; $env:RUST_BACKTRACE='1'
$name="rw$Seed"; $c="$BF\c-$name"; $R=[Random]::new($Seed); if(Test-Path $c){Remove-Item -Recurse -Force $c}
& "$PSScriptRoot\corpus.ps1" -At $c -Big 0|Out-Null; $d="$c\bf_a"; New-Item -ItemType Directory -Force "$c\bf_away"|Out-Null; Mark-Files $c
$all=@((Snap $c).Values|Sort-Object); $o=@(); $log=[IO.StreamWriter]::new("$BF\$name.log"); $log.AutoFlush=$true; $n=0; $opened=0; $go=0; $worst=0; $result='finished'; $titles=@{}
function Say($s){ $log.WriteLine("$n $s") }
function Size($h){ $q=New-Object B+RECT;[void][B]::GetClientRect($h,[ref]$q);$q }
function Press($h,$x,$y){ [B]::Post($h,0x200,0,[B]::XY($x,$y)); Start-Sleep -Milliseconds 25; [B]::Post($h,0x201,1,[B]::XY($x,$y)); Start-Sleep -Milliseconds 25; [B]::Post($h,0x202,0,[B]::XY($x,$y)) }
function Open-Window { $rows=@(Get-Rows); $files=@(0..([Math]::Max(0,$rows.Count-1))|Where-Object{ $rows[$_] -like '*.*' -and (Test-Path -LiteralPath "$d\$($rows[$_])" -PathType Leaf) }); if($files.Count -lt 3){return $null}
 $from=$R.Next(0,$files.Count-2); $to=[Math]::Min($files.Count-1,$from+$R.Next(1,8)); $x,$y=RowPt $files[$from]; [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 250; $x,$y=RowPt $files[$to]; [B]::Click($List,$x,$y,4); Start-Sleep -Milliseconds 250
 Say "selected $([B]::Send($List,0x1032,0,0)) rows, F2"; [B]::Key($Main,0x71); $null=Wait-Until {Dialog} 1500; Dialog }
Start-Bf $d $name 2100 1300; $u0=[B]::GetGuiResources($P.Handle,0),[B]::GetGuiResources($P.Handle,1)
$other=if($Outside){ Start-ThreadJob -ArgumentList $d,"$c\bf_away",$Seconds,$Seed -ScriptBlock { param($d,$away,$s,$seed) $r=[Random]::new($seed+7); $stop=[Environment]::TickCount64+$s*1000; $k=0;$no=0
  while([Environment]::TickCount64 -lt $stop){ Start-Sleep -Milliseconds $r.Next(150,1500); try{ if($r.Next(2)){ $f=[IO.Directory]::GetFiles($d); if($f.Count -gt 6){[IO.File]::Move($f[$r.Next($f.Count)],"$away\$seed-$k.png")} }else{ $f=[IO.Directory]::GetFiles($away); if($f.Count){[IO.File]::Move($f[$r.Next($f.Count)],"$d\back$k.png")} }; $k++ }catch{$no++} }; "from outside: $k moves, $no refused" } }
$words='a','1','pic','.png','new ','{n}','%','x','(','[0-9]+','(.*)','$1','\d','^','|','*',([string][char]0x05D0),'<','/','con','..'
$end=[Environment]::TickCount64+$Seconds*1000; $w=$null
try{ while([Environment]::TickCount64 -lt $end){ $n++; $w=Dialog
  if(-not $w){ $w=Open-Window; if(-not $w){ Say 'no window'; Start-Sleep -Milliseconds 300; continue }; if($Regex -and $opened -eq 0){ Start-Sleep -Milliseconds 300; Press $w 54 346 }; $opened++; $titles[[B]::Text($w)]=1; Start-Sleep -Milliseconds 400; if($Look -and $opened -eq 1){ Pic $w "$name-open"; Type-In $w 'pic'; Start-Sleep -Milliseconds 500; Pic $w "$name-typed" } }
  $q=Size $w; $x=$R.Next(0,[Math]::Max(1,$q.R)); $y=$R.Next(0,[Math]::Max(1,$q.B))
  switch($R.Next(12)){
   {$_ -le 2}{ $m=[int]($q.R/2); $to=@{tab1=@(($m-254),118);tab2=@(($m-86),118);tab3=@(($m+58),118);tab4=@(($m+238),118);first=@(300,262);second=@(($m+190),264);regex=@(54,346);help=@(354,346);duplicates=@(350,($q.B-180));capitals=@(820,($q.B-180));rename=@(($q.R-110),($q.B-62));go=@(($q.R-110),($q.B-62))}; $k=@($to.Keys|Sort-Object)[$R.Next($to.Count)]; Say "press $k"; if($k -in 'rename','go'){$script:go++}; Press $w $to[$k][0] $to[$k][1]; break }
   {$_ -le 4}{ Say "click $x,$y of $($q.R)x$($q.B)"; Press $w $x $y; break }
   {$_ -le 8}{ $t=$words[$R.Next($words.Count)]; Say "type $t"; Type-In $w $t; break }
   9{ $k=(0x09,0x08,0x2E,0x25,0x27,0x26,0x28,0x20,0x24,0x23)[$R.Next(10)]; Say "key $k"; 1..$R.Next(1,5)|ForEach-Object{[B]::Key($w,$k)}; break }
   10{ $k=(0x0D,0x1B,0x0D)[$R.Next(3)]; Say "key $k"; [B]::Key($w,$k); break }
   11{ $a=$R.Next(500,1700);$b=$R.Next(300,1300); Say "window $a x $b"; [void][B]::SetWindowPos($w,[IntPtr]::Zero,120,120,$a,$b,0x14) } }
  Start-Sleep -Milliseconds $R.Next(0,90); $P.Refresh(); if($P.HasExited){$result='EXITED 0x{0:X8}' -f $P.ExitCode;break}
  $t0=[Environment]::TickCount64; if(-not [B]::Alive($Main,8000)){ $P.Refresh(); $result=if($P.HasExited -or $P.WaitForExit(3000)){'EXITED 0x{0:X8}' -f $P.ExitCode}else{'HANG over 8 s'};break}; $ms=[Environment]::TickCount64-$t0; if($ms -gt $worst){$worst=$ms; if($ms -gt 200){Say "  slow answer: $ms ms"}} } }
finally{ $u1=if(-not $P.HasExited){[B]::GetGuiResources($P.Handle,0),[B]::GetGuiResources($P.Handle,1)}
 "seed $Seed : $result after $n steps, the window opened $opened times, Rename pressed $go times ($(@($titles.Keys) -join ', ')); slowest answer $worst ms; GDI $($u0[0]) to $(if($u1){$u1[0]}), USER $($u0[1]) to $(if($u1){$u1[1]})"
 if($other){ $null=Wait-Job $other -Timeout 5; Receive-Job $other }
 $w=Dialog; if($w -and -not $P.HasExited){ [B]::Key($w,0x1B); [B]::Key($w,0x1B); Start-Sleep -Milliseconds 700 }; Start-Sleep -Milliseconds 800
 $listed={ @(Get-ChildItem $c -Recurse -File|ForEach-Object FullName|Sort-Object) -join '|' }; $l1=& $listed; foreach($i in 1..20){ Start-Sleep -Milliseconds 700; $l2=& $listed; if($l1 -ceq $l2){break}; $l1=$l2 }   # Blaze may still be renaming: count only when nothing changes any more
 $now=@((Snap $c).Values|Sort-Object); $dif=@(Compare-Object $all $now); "files: $($all.Count) before, $($now.Count) after, $(if($dif.Count){"DIFFERENT: $(@($dif|Where-Object SideIndicator -eq '<=').Count) contents lost, $(@($dif|Where-Object SideIndicator -eq '=>').Count) new"}else{'the same contents'}); names that aren't the first ones: $(@(Get-ChildItem $d -File|Where-Object Name -notmatch '^(pic\d+|back\d+)\.png$').Count)"
 "stop: $(Stop-Bf)"; Get-Content "$BF\$name.err"|Where-Object{$_ -notmatch "^decode failed for item"}|Select-Object -Last 30; $log.Close() }
