# Open fields and folders that go away. Run one case at a time: another window that opens closes the address field.
param([ValidateSet('theme','gone','stay')][string]$Case)
. "$PSScriptRoot\common.ps1"
$c="$BF\c-fields-$PID"; & "$PSScriptRoot\corpus.ps1" -At $c -Big 0|Out-Null
$o=@("== $Case")
$drive='Q:'

# Waits, asking the main thread for an answer all the time.
function Watch([double]$s,$what){
 $end=[Environment]::TickCount64+$s*1000; $worst=0
 while([Environment]::TickCount64 -lt $end){
  $t=[Environment]::TickCount64; $a=[B]::Alive($Main,9000); $ms=[Environment]::TickCount64-$t; if($ms -gt $worst){$worst=$ms}
  if($P.HasExited){throw ("EXITED 0x{0:X8}" -f $P.ExitCode)}; if(-not $a){throw 'HANG over 9 s'}; Start-Sleep -Milliseconds 40 }
 $script:o+="${what}: $([B]::Send($List,0x1004,0,0)) rows, slowest answer $worst ms" }

# Settings is drawn by egui, so it has no controls to ask. These are its places at 100%, from the window's corner.
function Click-Settings([double]$x,[double]$y){
 $script:step=($script:step+3)%12; $px=[int]($x*$scale)+$step; $py=[int]($y*$scale)
 [B]::Post($h,0x200,0,[B]::XY($px,$py)); [B]::Post($h,0x201,1,[B]::XY($px,$py)); [B]::Post($h,0x202,0,[B]::XY($px,$py)); Start-Sleep -Milliseconds 600; Pic $h 'settings' }
# A click there gets lost now and then while Settings is behind the main window. So see whether the choices came up before one is picked.
function Spot([double]$x,[double]$y){ Pic $h "settings"; $b=[Drawing.Bitmap]::new("$BF\settings.png"); $v=$b.GetPixel([int]($x*$scale),[int]($y*$scale)); $b.Dispose(); $v }   # from the picture's corner
function Choices-Spot { (Spot 407 300).ToArgb() }
function Open-Appearance { foreach($try in 1..6){ $s=Spot 180 95.5; if($s.B-$s.R -gt 60){return}; Click-Settings 175 45; Start-Sleep -Milliseconds 300 }; throw "the Appearance tab did not open" }   # its line is blue
function Set-Theme([int]$i){   # 1 Light, 2 Dark
 foreach($try in 1..5){ $closed=Choices-Spot; Click-Settings 441 166
  if((Choices-Spot) -eq $closed){$script:lost++; continue}
  Click-Settings 435 (203+40*$i); Start-Sleep -Milliseconds 300; if((Is-Light) -eq $(if($i -eq 1){'L'}else{'D'})){return}; $script:lost++ } }
function Is-Light { Pic $Main 'theme'; $w=New-Object B+RECT;$l=New-Object B+RECT;[void][B]::GetWindowRect($Main,[ref]$w);[void][B]::GetWindowRect($List,[ref]$l)
 $b=[Drawing.Bitmap]::new("$BF\theme.png"); $v=$b.GetPixel(($l.R-$w.L-40),($l.B-$w.T-40)).GetBrightness(); $b.Dispose(); if($v -gt 0.6){'L'}else{'D'} }
function In-Field($f){ if($f -and $f -ne [IntPtr]::Zero){"field '$([B]::Text($f))'"}else{'field closed'} }

try{ switch($Case){
 'theme'{
  Start-Bf "$c\bf_a" "fields-$Case" 2100 1300; $null=Cmd 'File>Settings*'; Start-Sleep 1; $h=Dialog
  $scale=[B]::GetDpiForWindow($h)/96; $script:step=0; $script:lost=0; Open-Appearance
  $o+="rename field opens: $(Start-Rename 'pic05.png')"; [B]::SetText((Field $List),'half typed.png')
  Set-Theme 1; $o+="light wanted, $(Is-Light): $(In-Field (Field $List))"
  Set-Theme 2; $o+="dark wanted, $(Is-Light): $(In-Field (Field $List))"
  $o+="named without Return: $(Test-Path "$c\bf_a\half typed.png")"
  $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x0D); Start-Sleep 1}
  $o+="Return renames the right file: $((Test-Path "$c\bf_a\half typed.png") -and -not (Test-Path "$c\bf_a\pic05.png"))"
  $o+="address opens: $(Open-Address)"; [B]::SetText((Ctl 12),'C:\Wind'); Start-Sleep -Milliseconds 500
  Set-Theme 1; $o+="light wanted, $(Is-Light): $(In-Field (Ctl 12))"; Pic $Main "theme-offers"; $e=Ctl 12; if($e){[B]::Key($e,0x1B); Start-Sleep -Milliseconds 300}
  $null=Start-Rename 'pic06.png'; $seq=''; $use=@()
  1..6|ForEach-Object{ Set-Theme (1+$_%2); $seq+=Is-Light; $use+="$([B]::GetGuiResources($P.Handle,0))/$([B]::GetGuiResources($P.Handle,1))" }
  $o+="wanted DLDLDL, got $seq; clicks that Settings didn't take: $lost"; $o+="GDI/USER after each: $($use -join ' ')" }
 'gone'{
  $null=net use $drive 2>&1; if(-not $LASTEXITCODE -or (Test-Path "$drive\")){throw "$drive is in use here"}   # it may be somebody's, and offline
  $share="\\localhost\$($c[0])$"+$c.Substring(2); $o+=(net use $drive $share /persistent:no 2>&1|Out-String).Trim(); if($LASTEXITCODE){throw "could not connect $drive"}; $script:mapped=$true
  Start-Bf "$c\bf_a" "fields-$Case" 2100 1300; Go "$drive\bf_b"; Watch 1.5 "on $drive"; if((Address) -notlike "$drive*"){throw "never got to $drive"}
  $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'b1.png')); [B]::Dbl($List,$x,$y); Watch 1.5 'a photo opened from there'
  $null=net use $drive /delete /y 2>&1; $script:mapped=$false; $o+="disconnected: $(-not (Test-Path "$drive\"))"; Watch 1 'drive gone'
  $e=Ctl 4; [B]::SetText($e,'b1'); Watch 1 'filter'; [B]::SetText($e,''); Watch 0.7 'filter cleared'
  [B]::Click((Ctl 3),20,20); Watch 2.5 'Up'; Pic $Main 'gone-list'; $o+="   address $(Address)"
  Go "$drive\bf_a"; Watch 3 'typed again'; Pic $Main 'gone-address'; $e=Ctl 12; if($e){[B]::Key($e,0x1B); Start-Sleep -Milliseconds 300}
  Go "$c\bf_a"; Watch 2 'back'; $o+="   address $(Address)" }
 'stay'{
  Start-Bf "$c\bf_a" "fields-$Case" 2100 1300; Go '\\192.0.2.1\nothing\here'   # an address that's reserved for examples: nobody answers
  Watch 1.5 'waiting for the server'; Pic $Main 'stay-waiting'; Watch 25 'after it gave up'; Pic $Main 'stay-after'; $o+="   $(In-Field (Ctl 12))" }
 } }catch{$o+="script: line $($_.InvocationInfo.ScriptLineNumber) $($_.Exception.Message)"}
finally{ if($P){$o+=(Stop-Bf) -join ' '}; if($script:mapped){$null=net use $drive /delete /y 2>&1}; $o -join "`n" }
