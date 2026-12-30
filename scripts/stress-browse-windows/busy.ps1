param([string]$Case)
. "$PSScriptRoot\common.ps1"
$c="$BF\c-spin-$Case-$PID"; & "$PSScriptRoot\corpus.ps1" -At $c -Big 60|Out-Null
function Cpu([string]$what,[double]$s=2.5){ $P.Refresh(); $a=$P.TotalProcessorTime.TotalMilliseconds; Start-Sleep -Milliseconds ([int]($s*1000)); $P.Refresh(); "$what`: $([int](($P.TotalProcessorTime.TotalMilliseconds-$a)/$s/10))%" }
function Empty-Menu($pick){ $q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q); $x=$q.R-8;$y=$q.B-8; [B]::Post($List,0x204,2,[B]::XY($x,$y));[B]::Post($List,0x205,0,[B]::XY($x,$y)); $r=Menu-Pick $pick; Start-Sleep -Milliseconds 700; $r }
function Set-Filter($t){ $e=[B]::Kids($Pane)|Where-Object{[B]::GetDlgCtrlID($_) -eq 4 -and [B]::GetParent($_) -eq $Pane}|Select-Object -First 1; [B]::SetText($e,$t); Start-Sleep -Milliseconds 700 }
Start-Bf "$c\bf_b" "spin-$Case-$PID" 2100 1200
$o=@("== $Case",(Cpu 'at rest' 1.5))
try{ switch($Case){
 'new'{ $o+=Empty-Menu 'New folder'; $o+=Cpu 'after New folder'; $f=Field $List; $o+="field open $($f -ne [IntPtr]::Zero)"; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B);Start-Sleep -Milliseconds 400}; $o+=Cpu 'after Esc'; }
 'filter'{ Set-Filter '.png'; $o+=Cpu 'filter .png'; $o+=Empty-Menu 'New folder'; $o+=Cpu 'filter, New folder'; $o+="field open $((Field $List) -ne [IntPtr]::Zero)"; Set-Filter ''; $o+=Cpu 'filter cleared' }
 } }catch{$o+="script: $($_.InvocationInfo.ScriptLineNumber) $($_.Exception.Message)"}finally{ $o+=(Stop-Bf) -join ' '; $o -join "`n" }
