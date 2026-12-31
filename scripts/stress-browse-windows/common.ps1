# Shared by the Browse tests: starts a test Blaze with a profile of its own, muted, finds its windows, and posts messages to them only.
# Results, pictures and made-up files go to $env:BF_WORK, or to blaze-browse-tests in the temporary folder.
$ErrorActionPreference='Stop'
$BF=if($env:BF_WORK){$env:BF_WORK}else{"$env:TEMP\blaze-browse-tests"}; $null=New-Item -ItemType Directory -Force $BF
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition (Get-Content "$PSScriptRoot\window.cs" -Raw)
[void][B]::SetProcessDpiAwarenessContext([IntPtr](-4))
function Start-Bf([string]$Open,[string]$Name,[int]$W=2100,[int]$H=1200){
 $prof="$BF\prof-$Name"; New-Item -ItemType Directory -Force "$prof\BlazeViewer"|Out-Null; $toml="$prof\BlazeViewer\settings.toml"; $t=if(Test-Path $toml){(Get-Content $toml | Where-Object {$_ -notmatch "^browse_(open|width) "}) -join "`n"}else{""}; Set-Content $toml ("browse_open = true`nbrowse_width = $(if($script:PaneWidth){$script:PaneWidth}else{520}).0`n"+$t)|Out-Null
 $env:APPDATA=$prof;$env:LOCALAPPDATA=$prof
 if(-not $env:BF_EXE -or -not (Test-Path $env:BF_EXE)){ throw "Set BF_EXE to the blazeviewer.exe to test" }; $Exe=$env:BF_EXE; Write-Output "build: $(Split-Path (Split-Path $Exe) -Leaf)"
 # With BF_STALLS=1 Blaze writes down each time its window stands still for more than 100 ms, with the names of the functions it's in.
 if($env:BF_STALLS -eq '1'){ $env:PB_STALL_DIAG='1'; $env:PB_STALL_LOG="$BF\$Name.stalls.log"; Remove-Item -LiteralPath $env:PB_STALL_LOG -EA SilentlyContinue }
 $script:P=Start-Process $exe -ArgumentList (@(if(-not $script:TakesStarts){'--new-window'})+@('--windowed','--mute',"`"$Open`"")) -PassThru -RedirectStandardError "$BF\$Name.err" -RedirectStandardOutput "$BF\$Name.out"
 $null=$P.Handle; $script:Main=[IntPtr]::Zero
 for($i=0;$i -lt 80 -and $Main -eq [IntPtr]::Zero -and -not $P.HasExited;$i++){Start-Sleep -Milliseconds 125;$script:Main=[B]::Top($P.Id,'Window Class')}
 if($Main -eq [IntPtr]::Zero){throw "no window (exited: $($P.HasExited))"}
 Start-Sleep -Milliseconds 700
 [void][B]::SetWindowPos($Main,[IntPtr]::Zero,60,60,$W,$H,0x14)   # no activation, no z-order change
 [B]::Open($P.Id); Start-Sleep -Milliseconds 500; Find-Bf }
function Find-Bf { $script:Pane=[B]::Kid($Main,'BlazeBrowsePane',$false); $script:List=[B]::Kid($Main,'SysListView32',$false); $script:Tree=[B]::Kid($Main,'SysTreeView32',$false) }
# With BF_STOP_ON_INPUT=1 a test ends as soon as somebody uses the PC: the next wait throws, once, and the script then puts back the clipboard and closes
# its window as it always does.
# It says what it can about the input, so that somebody can be told from a program: the mouse, the Alt key, and which program is in front.
$input0=[B]::LastInput(); $leaving=$false; $mouse0=[B]::Mouse(); $null=[B]::AltTapped()
function Stop-If-Used { if($env:BF_STOP_ON_INPUT -eq "1" -and -not $script:leaving -and [B]::LastInput() -ne $script:input0){ $script:leaving=$true; $f=[B]::Front(); throw "SOMEBODY IS HERE: stopped halfway (at $(Get-Date -Format HH:mm:ss), mouse moved $([B]::Mouse() -ne $script:mouse0), Alt $([B]::AltTapped()), in front $((Get-Process -Id $f -EA SilentlyContinue).Name)$(if($P -and $f -eq $P.Id){', this test'}), windows of the test $(if($P -and -not $P.HasExited){@([B]::Tops($P.Id)).Count}))" } }
function Wait-Until([scriptblock]$c,[int]$ms=3000){ $t=[Environment]::TickCount64; while([Environment]::TickCount64-$t -lt $ms){ Stop-If-Used; if(& $c){return $true}; Start-Sleep -Milliseconds 25 }; $false }
function Get-Rows { $n=[B]::Send($List,0x1004,0,0); if($n -gt 0){0..($n-1)|ForEach-Object{[B]::ItemText($List,$_,0)}} }
function Popup { [B]::Top($P.Id,'#32768') }
function RowPt([int]$row){ $r=[B]::ItemRect($List,$row,1); [int](($r.L+$r.R)/2); [int](($r.T+$r.B)/2) }
function Menu-Pick([string]$like){ if(-not (Wait-Until {(Popup) -ne [IntPtr]::Zero})){return "no menu"}; $m=Popup; $items=[B]::Menu($m); $k=0;$at=-1
 foreach($s in $items){ if($s){ $k++; if($s -like $like){$at=$k;break} } }
 if($at -lt 0){[B]::Key($m,0x1B);return "not in menu: $($items -join ' | ')"}
 1..$at|ForEach-Object{[B]::Key($m,0x28)}; [B]::Key($m,0x0D); if(Wait-Until {(Popup) -eq [IntPtr]::Zero}){"picked $s"}else{"menu stayed"} }
function Field([IntPtr]$of){ [B]::Kid($of,'Edit',$true) }
function Shot-Bf([string]$name){ $r=New-Object B+RECT;[void][B]::GetWindowRect($Main,[ref]$r);$b=New-Object Drawing.Bitmap ($r.R-$r.L),($r.B-$r.T);$g=[Drawing.Graphics]::FromImage($b);$dc=$g.GetHdc();[void][B]::PrintWindow($Main,$dc,2);$g.ReleaseHdc($dc);$g.Dispose();$b.Save("$BF\$name.png");$b.Dispose();"$BF\$name.png" }

# The stalls of this run. The one at every start, in the search for graphics drivers, is known (#413) and only counted.
function Stalls { if($env:BF_STALLS -ne '1'){ return }; $f=$env:PB_STALL_LOG; if(-not (Test-Path -LiteralPath $f)){ return 'stalls: no log was written' }; $all=@((Get-Content -LiteralPath $f -Raw) -split '(?m)^(?=stall at )'|Where-Object{$_ -like 'stall at*'}); $new=@($all|Where-Object{$_ -notmatch 'wgpu.*Instance.*new'})
 "stalls: $($all.Count), of which at the start in the graphics drivers $($all.Count-$new.Count)"; $new|Select-Object -First 6|ForEach-Object{ ($_.Trim() -split "`r?`n"|Select-Object -First 14) -join "`n     " } }
function Stop-Bf { End-Bf; Stalls }
function End-Bf { $P.Refresh(); if($P.HasExited){return "EXITED by itself, code 0x{0:X8}" -f $P.ExitCode}
 # Somebody is waiting for the screen, so a question about checked files or an open menu doesn't hold it up.
 if($leaving){ [B]::Post($Main,0x10,0,0); if(-not $P.WaitForExit(700)){ $P.Kill(); $null=$P.WaitForExit(2000); return 'ended at once, because somebody is back' }; return 'closed, because somebody is back' }
 $pop=(Popup) -ne [IntPtr]::Zero; $f=[B]::Focus($Main); $fc=if($f -ne [IntPtr]::Zero){"$([B]::Cls($f)) id $([B]::GetDlgCtrlID($f))"}else{'none'}
 "before close: menu open $pop, keyboard at $fc, rename field $((Field $List) -ne [IntPtr]::Zero)/$((Field $Tree) -ne [IntPtr]::Zero)"
 "Blaze used $([Math]::Round($P.TotalProcessorTime.TotalSeconds,1)) s of processor in $([Math]::Round(((Get-Date)-$P.StartTime).TotalSeconds,1)) s, $([int]($P.WorkingSet64/1MB)) MB"
 [B]::Post($Main,0x10,0,0); $t=[Environment]::TickCount64
 if($P.WaitForExit(5000)){return "closed after $([Environment]::TickCount64-$t) ms, code 0x{0:X8}" -f $P.ExitCode}
 "STUCK 5 s after close: menu open $((Popup) -ne [IntPtr]::Zero), window exists $([B]::IsWindow($Main)) visible $([B]::IsWindowVisible($Main)), answers $([B]::Alive($Main,2000))"
 $c0=$P.TotalProcessorTime; Start-Sleep -Milliseconds 1000; $P.Refresh(); "threads $($P.Threads.Count), CPU in 1 s: $([int]($P.TotalProcessorTime-$c0).TotalMilliseconds) ms"
 $dbg="${env:ProgramFiles(x86)}\Windows Kits\10\Debuggers\$([Runtime.InteropServices.RuntimeInformation]::OSArchitecture)\cdb.exe".ToLower()
 if(Test-Path $dbg){ & $dbg -pv -p $P.Id -y (Split-Path $P.Path) -c '~0 kn 60; .echo ALL; ~*kn 14; qd' 2>&1 | Set-Content "$BF\stuck-$($P.Id).txt"; "stacks: $BF\stuck-$($P.Id).txt" }
 # Without the debugger: the first frames of every thread, by our own sampler, which is for ARM64.
 elseif([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64'){ try{ if(-not ('Sampler' -as [type])){ Add-Type -Path "$PSScriptRoot\sampler.cs" }; $all=@($P.Threads|Sort-Object StartTime); $l=foreach($x in $all){ "=== thread $($x.Id), started $($x.StartTime.ToString('HH:mm:ss.fff')), $($x.ThreadState) $(if($x.ThreadState -eq 'Wait'){$x.WaitReason})"; [Sampler]::Run($P,$x.Id,1,1,1)|Where-Object{$_ -notlike '---*'}|ForEach-Object{ if($_ -like '=== in how many*'){ $skip=$true }; if(-not $skip){ "   $_" } }; $skip=$false }; $l|Set-Content "$BF\stuck-$($P.Id).txt"; "stacks: $BF\stuck-$($P.Id).txt" }catch{ "no stacks: $($_.Exception.Message)" } }
 if((Popup) -ne [IntPtr]::Zero){ [B]::Key((Popup),0x1B); "Esc to the menu: exited $($P.WaitForExit(4000))" }
 $late=$P.WaitForExit(8000); "by itself within 8 s more: $late"; if(-not $late){$P.Kill();"had to be killed"} }
Add-Type 'using System;using System.Runtime.InteropServices;public class T{[DllImport("kernel32.dll")]static extern IntPtr OpenThread(uint a,bool i,uint id);[DllImport("kernel32.dll")]static extern bool CloseHandle(IntPtr h);[DllImport("kernel32.dll")]static extern int GetThreadDescription(IntPtr h,out IntPtr s);public static string Name(uint id){var h=OpenThread(0x1000,false,id);if(h==IntPtr.Zero)return "?";IntPtr s;GetThreadDescription(h,out s);CloseHandle(h);return Marshal.PtrToStringUni(s);}}'

# The pane's own controls: 1 Back, 3 Up, 4 the filter, 12 the address.
function Ctl([int]$id){ [B]::Kids($Pane)|Where-Object{[B]::GetParent($_) -eq $Pane -and [B]::GetDlgCtrlID($_) -eq $id -and [B]::IsWindowVisible($_)}|Select-Object -First 1 }
# The point is right of the last name: on a name before it, the click would go to that folder, which it did with a last name
# of one letter while the point was further left.
# A posted click is lost now and then, or another window takes the keyboard for a moment and the field closes again: so up to four times.
function Open-Address { foreach($again in 1..4){ if(Ctl 1){ $q=New-Object B+RECT;[void][B]::GetClientRect($Pane,[ref]$q); $b=New-Object B+RECT;[void][B]::GetClientRect((Ctl 1),[ref]$b); $x=$q.R-[int]($b.B*0.65); $y=16+[int]($b.B/2); [B]::Post($Pane,0x201,1,[B]::XY($x,$y));[B]::Post($Pane,0x202,0,[B]::XY($x,$y)); if(Wait-Until {Ctl 12} 1200){ return $true } }; Start-Sleep -Milliseconds 400 }; $false }
# The field closes when its window loses the keyboard. Then what was typed is gone, and it's done once more.
function Go($to){ foreach($try in 1..4){ if(-not (Open-Address)){ throw "the address field did not open (is another window taking the keyboard?) In front: $((Get-Process -Id ([B]::Front()) -EA 0).Name)" }; $e=Ctl 12; [B]::SetText($e,$to); Start-Sleep -Milliseconds 300; if((Ctl 12) -eq $e -and [B]::Text($e) -ceq $to){ [B]::Key($e,0x0D); return }; $script:GoAgain++; Start-Sleep -Milliseconds 500 }; throw "the address field doesn't stay open. In front: $((Get-Process -Id ([B]::Front()) -EA 0).Name)" }
function Address { if(-not (Open-Address)){return '?'}; $e=Ctl 12; $t=[B]::Text($e); [B]::Key($e,0x1B); Start-Sleep -Milliseconds 300; $t }
function Pic($h,$n){ $r=New-Object B+RECT;[void][B]::GetWindowRect($h,[ref]$r);$b=New-Object Drawing.Bitmap ($r.R-$r.L),($r.B-$r.T);$g=[Drawing.Graphics]::FromImage($b);$dc=$g.GetHdc();[void][B]::PrintWindow($h,$dc,2);$g.ReleaseHdc($dc);$g.Dispose();$b.Save("$BF\$n.png");$b.Dispose() }
function Cmd($like){ $bar=[B]::Bar($Main); $n=$bar.Keys|Where-Object{$_ -like $like}|Select-Object -First 1; if(-not $n){return "no menu item like $like"}; [B]::Post($Main,0x111,$bar[$n],0); Start-Sleep -Milliseconds 1500; "menu '$n'" }
function Dialog { [B]::Tops($P.Id)|Where-Object{$_ -ne $Main -and [B]::Cls($_) -eq 'Window Class'}|Select-Object -First 1 }
# A place in a picture of the whole window (Pic), as a click needs it: clicks count from below the title bar and the menu bar.
function In-Picture($px,$py){ $r=New-Object B+RECT; [void][B]::GetWindowRect($Main,[ref]$r); $at=[B]::Inside($Main); ($px-($at[0]-$r.L)),($py-($at[1]-$r.T)) }
function Start-Rename($n){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$n)); [B]::Post($List,0x204,2,[B]::XY($x,$y));[B]::Post($List,0x205,0,[B]::XY($x,$y)); $null=Menu-Pick 'Rename'; [bool](Wait-Until {(Field $List) -ne [IntPtr]::Zero} 2000) }
# Every made-up file gets its own content, so that a mix-up shows.
function Mark-Files($in){ $k=0; Get-ChildItem $in -Recurse -File | ForEach-Object { $k++; $fs=[IO.File]::Open($_.FullName,'Append'); $fs.Write([BitConverter]::GetBytes([int]$k),0,4); $fs.Close() } }
function Snap($in){ $h=@{}; Get-ChildItem $in -Recurse -File | ForEach-Object { $f=$_.FullName; try{ $h[$f.Substring($in.Length+1)]=(Get-FileHash -LiteralPath $f -Algorithm MD5 -ErrorAction Stop).Hash }catch{ if(Test-Path -LiteralPath $f){ throw } } }; $h }   # one that has just gone isn't there
function Changed($a,$b){ $g=@($a.Keys|Where-Object{-not $b.ContainsKey($_)}|Sort-Object); $n=@($b.Keys|Where-Object{-not $a.ContainsKey($_)}|Sort-Object); $x=@($a.Keys|Where-Object{$b.ContainsKey($_) -and $b[$_] -ne $a[$_]}); "gone: [$($g -join ', ')] new: [$($n -join ', ')] other content: [$($x -join ', ')]" }
# Typing into a window that draws its own fields (egui). A key without Shift makes its letter in the program itself, as a real one does.
# The key goes up a little later: if "up" is waiting already when the letter is made, winit gives the key no letter.
# Any other character is sent beside a key that means nothing; those can get lost when the program looks in between the two messages.
function Type-In($h,[string]$text,[int]$gap=12){ foreach($l in $text.ToCharArray()){ $k=[B]::VkKeyScanW($l); if($k -ge 0 -and $k -lt 256){ [B]::Down($h,$k,$false); Start-Sleep -Milliseconds $gap; [B]::Up($h,$k) }else{ [B]::Post($h,0x100,0xE8,1); [B]::Post($h,0x102,[int]$l,1); [B]::Post($h,0x101,0xE8,[long]0xC0000001) }; Start-Sleep -Milliseconds $gap } }
# Another program may hold the clipboard for a moment, such as the one that shares it between a virtual machine and the computer it runs on.
function Clip([scriptblock]$do){ foreach($n in 1..30){ try{ return (& $do) }catch{ Start-Sleep -Milliseconds 100 } }; throw 'another program keeps the clipboard' }
# What's on the clipboard is kept in memory only, never shown or written anywhere. Some kinds can't be kept.
function Keep-Clipboard { $old=Clip {[Windows.Forms.Clipboard]::GetDataObject()}; $k=New-Object Windows.Forms.DataObject; $n=0; if($old){ foreach($f in $old.GetFormats($false)){ try{ $v=$old.GetData($f,$false); if($null -ne $v){ $k.SetData($f,$false,$v); $n++ } }catch{} } }; $p=Clip {[Windows.Forms.Clipboard]::GetImage()}; if($p){ $k.SetImage($p); $n++ }; if($n){ $k } }
function Put-Back($kept){ if($kept){ Clip {[Windows.Forms.Clipboard]::SetDataObject($kept,$true,30,100)} }else{ Clip {[Windows.Forms.Clipboard]::Clear()} } }
# Files on the clipboard as Explorer puts them there after Copy or Cut.
function Give-Files([string[]]$paths,[bool]$cut){ $d=New-Object Windows.Forms.DataObject; $l=New-Object Collections.Specialized.StringCollection; foreach($p in $paths){ $null=$l.Add($p) }; $d.SetFileDropList($l); $d.SetData('Preferred DropEffect',$false,[IO.MemoryStream]::new([byte[]]($(if($cut){2}else{5}),0,0,0))); Clip {[Windows.Forms.Clipboard]::SetDataObject($d,$true)} }
# The list of the checked files: a row in the sidebar, or since 31 December 2026 a pinned row right above the sidebar's tree.
function Open-Checked { $t=@([B]::TreeItems($Tree)|Where-Object{$_.Name -like 'Checked*'})[0]; if($t){ [B]::Click($Tree,$t.X,$t.Y) }else{ $a=New-Object B+RECT; [void][B]::GetWindowRect($Tree,[ref]$a); $b=New-Object B+RECT; [void][B]::GetWindowRect($Pane,[ref]$b); [B]::Click($Pane,($a.L-$b.L)+60,($a.T-$b.T)-[int](17*[B]::GetDpiForWindow($Main)/96)) }; Start-Sleep -Milliseconds 1000 }
