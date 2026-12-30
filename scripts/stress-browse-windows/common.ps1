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
 $script:P=Start-Process $exe -ArgumentList @('--new-window','--windowed','--mute',"`"$Open`"") -PassThru -RedirectStandardError "$BF\$Name.err" -RedirectStandardOutput "$BF\$Name.out"
 $null=$P.Handle; $script:Main=[IntPtr]::Zero
 for($i=0;$i -lt 80 -and $Main -eq [IntPtr]::Zero -and -not $P.HasExited;$i++){Start-Sleep -Milliseconds 125;$script:Main=[B]::Top($P.Id,'Window Class')}
 if($Main -eq [IntPtr]::Zero){throw "no window (exited: $($P.HasExited))"}
 Start-Sleep -Milliseconds 700
 [void][B]::SetWindowPos($Main,[IntPtr]::Zero,60,60,$W,$H,0x14)   # no activation, no z-order change
 [B]::Open($P.Id); Start-Sleep -Milliseconds 500; Find-Bf }
function Find-Bf { $script:Pane=[B]::Kid($Main,'BlazeBrowsePane',$false); $script:List=[B]::Kid($Main,'SysListView32',$false); $script:Tree=[B]::Kid($Main,'SysTreeView32',$false) }
# With BF_STOP_ON_INPUT=1 a test ends as soon as somebody uses the PC: the next wait throws, once, and the script then puts back the clipboard and closes
# its window as it always does.
$input0=[B]::LastInput(); $leaving=$false
function Stop-If-Used { if($env:BF_STOP_ON_INPUT -eq '1' -and -not $script:leaving -and [B]::LastInput() -ne $script:input0){ $script:leaving=$true; throw 'SOMEBODY IS HERE: stopped halfway' } }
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

function Stop-Bf { $P.Refresh(); if($P.HasExited){return "EXITED by itself, code 0x{0:X8}" -f $P.ExitCode}
 $pop=(Popup) -ne [IntPtr]::Zero; $f=[B]::Focus($Main); $fc=if($f -ne [IntPtr]::Zero){"$([B]::Cls($f)) id $([B]::GetDlgCtrlID($f))"}else{'none'}
 "before close: menu open $pop, keyboard at $fc, rename field $((Field $List) -ne [IntPtr]::Zero)/$((Field $Tree) -ne [IntPtr]::Zero)"
 "Blaze used $([Math]::Round($P.TotalProcessorTime.TotalSeconds,1)) s of processor in $([Math]::Round(((Get-Date)-$P.StartTime).TotalSeconds,1)) s, $([int]($P.WorkingSet64/1MB)) MB"
 [B]::Post($Main,0x10,0,0); $t=[Environment]::TickCount64
 if($P.WaitForExit(5000)){return "closed after $([Environment]::TickCount64-$t) ms, code 0x{0:X8}" -f $P.ExitCode}
 "STUCK 5 s after close: menu open $((Popup) -ne [IntPtr]::Zero), window exists $([B]::IsWindow($Main)) visible $([B]::IsWindowVisible($Main)), answers $([B]::Alive($Main,2000))"
 $c0=$P.TotalProcessorTime; Start-Sleep -Milliseconds 1000; $P.Refresh(); "threads $($P.Threads.Count), CPU in 1 s: $([int]($P.TotalProcessorTime-$c0).TotalMilliseconds) ms"
 $dbg="${env:ProgramFiles(x86)}\Windows Kits\10\Debuggers\$([Runtime.InteropServices.RuntimeInformation]::OSArchitecture)\cdb.exe".ToLower()
 if(Test-Path $dbg){ & $dbg -pv -p $P.Id -y (Split-Path $P.Path) -c '~0 kn 60; .echo ALL; ~*kn 14; qd' 2>&1 | Set-Content "$BF\stuck-$($P.Id).txt"; "stacks: $BF\stuck-$($P.Id).txt" }
 if((Popup) -ne [IntPtr]::Zero){ [B]::Key((Popup),0x1B); "Esc to the menu: exited $($P.WaitForExit(4000))" }
 $late=$P.WaitForExit(8000); "by itself within 8 s more: $late"; if(-not $late){$P.Kill();"had to be killed"} }
Add-Type 'using System;using System.Runtime.InteropServices;public class T{[DllImport("kernel32.dll")]static extern IntPtr OpenThread(uint a,bool i,uint id);[DllImport("kernel32.dll")]static extern bool CloseHandle(IntPtr h);[DllImport("kernel32.dll")]static extern int GetThreadDescription(IntPtr h,out IntPtr s);public static string Name(uint id){var h=OpenThread(0x1000,false,id);if(h==IntPtr.Zero)return "?";IntPtr s;GetThreadDescription(h,out s);CloseHandle(h);return Marshal.PtrToStringUni(s);}}'

# The pane's own controls: 1 Back, 3 Up, 4 the filter, 12 the address.
function Ctl([int]$id){ [B]::Kids($Pane)|Where-Object{[B]::GetParent($_) -eq $Pane -and [B]::GetDlgCtrlID($_) -eq $id -and [B]::IsWindowVisible($_)}|Select-Object -First 1 }
# The point is right of the last name: on a name before it, the click would go to that folder, which it did with a last name
# of one letter while the point was further left.
function Open-Address { $q=New-Object B+RECT;[void][B]::GetClientRect($Pane,[ref]$q); $b=New-Object B+RECT;[void][B]::GetClientRect((Ctl 1),[ref]$b); $x=$q.R-[int]($b.B*0.65); $y=16+[int]($b.B/2); [B]::Post($Pane,0x201,1,[B]::XY($x,$y));[B]::Post($Pane,0x202,0,[B]::XY($x,$y)); [bool](Wait-Until {Ctl 12} 1500) }
function Go($to){ if(-not (Open-Address)){ throw 'the address field did not open (is another window taking the keyboard?)' }; $e=Ctl 12; [B]::SetText($e,$to); Start-Sleep -Milliseconds 300; [B]::Key($e,0x0D) }
function Address { if(-not (Open-Address)){return '?'}; $e=Ctl 12; $t=[B]::Text($e); [B]::Key($e,0x1B); Start-Sleep -Milliseconds 300; $t }
function Pic($h,$n){ $r=New-Object B+RECT;[void][B]::GetWindowRect($h,[ref]$r);$b=New-Object Drawing.Bitmap ($r.R-$r.L),($r.B-$r.T);$g=[Drawing.Graphics]::FromImage($b);$dc=$g.GetHdc();[void][B]::PrintWindow($h,$dc,2);$g.ReleaseHdc($dc);$g.Dispose();$b.Save("$BF\$n.png");$b.Dispose() }
function Cmd($like){ $bar=[B]::Bar($Main); $n=$bar.Keys|Where-Object{$_ -like $like}|Select-Object -First 1; if(-not $n){return "no menu item like $like"}; [B]::Post($Main,0x111,$bar[$n],0); Start-Sleep -Milliseconds 1500; "menu '$n'" }
function Dialog { [B]::Tops($P.Id)|Where-Object{$_ -ne $Main -and [B]::Cls($_) -eq 'Window Class'}|Select-Object -First 1 }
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
