# Shared by drag-out.ps1 and drag-long.ps1: real drags from Browse's list to an Explorer window of the test's own, and what has to be true afterwards. Loaded after common.ps1 and real.ps1, with $c, $here, $there, $start and $name set.
$checks=0; $bad=0; $shots=0; $none='gone: [] new: [] other content: []'; $ex=$null; $view=$null
function Step($s){ [IO.File]::AppendAllText("$BF\$name.steps","$([datetime]::Now.ToString('HH:mm:ss.fff')) $s`n") }
function Expect($what,$ok,$got){ $script:checks++; Step "$(if($ok){'right'}else{'WRONG'}): $what"; if($ok){ $script:o+="   right: $what" }else{ $script:bad++; $script:o+="   WRONG: $what`n      $got"; if(-not $P.HasExited){ Pic $Main "$name-wrong$bad" } } }
# Is every content there was at the start still somewhere?
function Nothing-Lost($what){ $now=@((Snap $c).Values); $lost=@($start.Keys|Where-Object{$start[$_] -notin $now}); Expect "${what}: no file is lost" (-not $lost.Count) ($lost -join ', ') }
function Files-Are($what,$before,$want,[int]$ms=8000){ $script:was=$before; $script:want=$want; $ok=[bool](Until { (Changed $script:was (Snap $script:c)) -eq $script:want } $ms); if(-not $ok){ Pic $ex "$name-explorer$checks" }; Expect "${what}: $want" $ok "got $(Changed $before (Snap $c))$(if(Asks){"; Explorer asks: '$(@(Asks|ForEach-Object{[B]::Text($_)}) -join "', '")'"})"; $ok }
# Blaze's list shows what's in the folder, and nothing else.
function List-Is($what,$dir=$here){ $t=[Environment]::TickCount64; $script:inDir=$dir; $script:lists=''; $ok=[bool](Until { $script:lists=(@(Get-Rows)|Sort-Object) -join ' '; $script:holds=(@(Get-ChildItem $script:inDir|ForEach-Object Name)|Sort-Object) -join ' '; $script:lists -ceq $script:holds } 6000); Expect "${what}: Browse lists what's there$(if($ok){", after $([Environment]::TickCount64-$t) ms"})" $ok "lists $lists, there is $holds" }
function Row-At($n){ $i=[array]::IndexOf(@(Get-Rows),$n); if($i -lt 0){ throw "no row $n in $(@(Get-Rows) -join ' ')" }; $p=[B]::ItemRect($List,$i,2); $l=New-Object B+RECT;[void][B]::GetWindowRect($List,[ref]$l); ($l.L+$p.L+20),[int]($l.T+($p.T+$p.B)/2) }
# A folder's row in the sidebar, as a point on the screen.
function Lit-Row { $h=[B]::Send($Tree,0x110A,8,0); (@([B]::InSight($Tree)|Where-Object H -eq $h)|Select-Object -First 1).Name }
function Tree-At($n){ if(-not [B]::IsWindowVisible($Tree)){ throw 'the sidebar is not shown' }; $w=[B]::Find($Tree,$n); if(-not $w){ throw "no folder $n in the sidebar" }; $null=[B]::Send($Tree,0x110B,5,$w.H); Pump 400; $g=[B]::InSight($Tree)|Where-Object Name -ceq $n|Select-Object -First 1; if(-not $g){ throw "$n isn't in sight in the sidebar: $(@([B]::InSight($Tree)|ForEach-Object Name) -join ', ')" }; $r=New-Object B+RECT;[void][B]::GetWindowRect($Tree,[ref]$r); ($r.L+$g.X+8),($r.T+$g.Y) }
function Pick($rows){ $first=$true; foreach($r in @($rows)){ if(-not (Until {$r -in @(Get-Rows)} 4000)){ throw "no row $r" }; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$r)); [B]::Click($List,$x,$y,$(if($first){0}else{8})); $first=$false; Pump 250 }; Pump 300 }
# An empty place at the foot of the Explorer window's files.
function Empty-Place($h=$ex){ $v=[B]::Kid($h,'SHELLDLL_DefView',$true); if($v -eq [IntPtr]::Zero){ throw 'Explorer has no list' }; $r=New-Object B+RECT;[void][B]::GetWindowRect($v,[ref]$r); ($r.R-60),($r.B-50) }
function Screen-Pic($x,$y,$n,$w=640,$h=260){ $b=New-Object Drawing.Bitmap $w,$h; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen([Math]::Max(0,$x-[int]($w/2)),[Math]::Max(0,$y-[int]($h/2)),0,0,$b.Size); $g.Dispose(); $b.Save("$BF\$n.png"); $b.Dispose() }
# One real drag. $end: drop, or esc to call it off over the place. $words: a name for a picture of what's at the pointer.
function Drag-It($from,$to,$onto,[int]$hold=0,$end='drop',$words='',$row=''){ if([B]::At($from[0],$from[1]) -ne $Main){ throw 'something covers the row' }; $h=[B]::At($to[0],$to[1]); if($h -ne $onto){ throw "something covers the place to drop: $([B]::Cls($h))" }
 foreach($k in 1..3){ [GC]::Collect(); [GC]::WaitForPendingFinalizers(); [Windows.Forms.Application]::DoEvents() }; Step "drag, key $hold, $end"; Real { $script:dragged=[B]::RealHold($from[0],$from[1],$to[0],$to[1],$onto,$env:BF_STOP_ON_INPUT -eq '1',$hold) }
 if($dragged -eq 'somebody'){ $script:leaving=$true; throw 'SOMEBODY IS HERE: the drag was called off' }; if($dragged){ throw "the drag was called off: $dragged" }
 # The sidebar scrolls while the pointer is near its edge, and network drives are in it too: nothing is dropped there unless the row that's lit is the one it's meant for.
 if($row){ Start-Sleep -Milliseconds 300; $lit=Lit-Row; if($lit -cne $row){ Real {[B]::LetGo()}; throw "the row that's lit is '$lit', not '$row': called off" } }
 if($words){ Start-Sleep -Milliseconds 700; $script:shots++; Screen-Pic $to[0] $to[1] "$name-words$shots"; $script:o+="      words${shots}: $words" }
 Real { if($end -eq 'esc'){ [B]::LetGo() }else{ [B]::RealDrop($hold) } }; Step 'let go'; if(-not $AtOnce){ Pump 250 } }
function Out($rows,[int]$hold=0,$end='drop',$words=''){ Pick $rows; Drag-It (Row-At @($rows)[0]) (Empty-Place) $ex $hold $end $words }
# Questions and progress of Explorer's that weren't there at the start.
function Ops { foreach($q in Get-Process explorer){ [B]::Tops($q.Id)|Where-Object{ [B]::Cls($_) -in 'OperationStatusWindow','#32770' } } }
function Asks { @(Ops|Where-Object{ "$_" -notin $ops0 }) }
function Look-At($h,$what){ $script:shots++; Pic $h "$name-$shots"; $script:o+="      picture ${shots}: $what" }
# One of the buttons in a question of Explorer's.
function Press-In($h,$like){ $root=[Windows.Automation.AutomationElement]::FromHandle($h); $all=@($root.FindAll('Descendants',[Windows.Automation.Condition]::TrueCondition)|Where-Object{$_.Current.Name -like $like -and $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button}); if(-not $all.Count){ return "no button like $like among: $(@($root.FindAll('Descendants',[Windows.Automation.Condition]::TrueCondition)|ForEach-Object{$_.Current.Name}|Where-Object{$_}) -join ' | ')" }; $all[0].GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); "pressed '$($all[0].Current.Name)'" }
# Explorer's own Undo, only right after a move that was seen to be this test's: it would take back whatever came last.
function Explorer-Undo { Raise $ex; Click-Title $ex; $k=Tap-Key @(0x11) 0x5A; if($k -notlike 'to Explorer*'){ throw "Ctrl+Z went $k" }; Pump 300 }
function Explorer-At($p){ $view.Navigate2($p); if(-not (Until { try{ $view.Document.Folder.Self.Path -eq $p }catch{$false} } 8000)){ throw "Explorer does not show $p" }; Pump 1200 }
function Back-And-Forth($what,$rows,$want,[int]$hold=0){ $s=Snap $c; Out $rows $hold 'drop' $what; if(Files-Are $what $s $want){ List-Is $what; if($want -notlike 'gone: `[`]*'){ Explorer-Undo; $null=Files-Are "$what, Explorer's Ctrl+Z" $s $none; List-Is "$what, Explorer's Ctrl+Z" } }; Nothing-Lost $what }
function Title { [B]::Text($Main) }
function Checked-Says { @([B]::BarItems($Main,'File')|Where-Object{$_ -match 'Checked'}|ForEach-Object{ ($_ -split "`t")[0] }) -join ' | ' }
function Check-Row($n){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$n)); [B]::Post($List,0x204,2,[B]::XY($x,$y)); [B]::Post($List,0x205,0,[B]::XY($x,$y)); $r=Menu-Pick 'Check*'; Pump 300; if($r -notlike 'picked*'){ throw "check ${n}: $r" } }
function Alive-Now($what){ $t=[Environment]::TickCount64; $a=[B]::Alive($Main,3000); Expect "${what}: Blaze answers" ($a -and -not $P.HasExited) "$([Environment]::TickCount64-$t) ms" }
