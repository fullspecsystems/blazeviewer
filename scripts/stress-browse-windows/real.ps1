# Real mouse and real keys, and an Explorer window of the test's own, for the few scripts that need them. Loaded after common.ps1. Real input goes to whatever is in front, so look there first.
Add-Type -AssemblyName System.Windows.Forms,UIAutomationClient,UIAutomationTypes
# The script's own input isn't somebody's. This says so to the waiting scripts, with the time when somebody really was here last.
$mine="$BF\mine.txt"; $person=$input0; if(Test-Path $mine){ $m=(Get-Content $mine -Raw).Trim().Split(' '); if($m[0] -eq "$input0"){ $person=$m[1] } }
function Real([scriptblock]$do){ Stop-If-Used; & $do; Start-Sleep -Milliseconds 16; $script:input0=[B]::LastInput(); Set-Content $mine "$script:input0 $person" }
function Pump([int]$ms){ $t=[Environment]::TickCount64; do{ [Windows.Forms.Application]::DoEvents(); Stop-If-Used; Start-Sleep -Milliseconds 5 }while([Environment]::TickCount64-$t -lt $ms) }
function Until([scriptblock]$c,[int]$ms=3000){ $t=[Environment]::TickCount64; while([Environment]::TickCount64-$t -lt $ms){ if(& $c){ return $true }; Pump 10 }; $false }
function To($x,$y){ Real {[B]::RealMove($x,$y)}; $p=[B]::Mouse().Split(','); if([Math]::Abs($p[0]-$x) -gt 3 -or [Math]::Abs($p[1]-$y) -gt 3){ throw "the pointer is at $($p -join ','), not at $x,$y (is somebody moving it?)" } }
function Tap-Mouse { Real {[B]::RealButton($true)}; Pump 40; Real {[B]::RealButton($false)} }
# One notch of the wheel is 120, and down is negative.
function Turn-Wheel([int]$by){ Real {[B]::RealWheel($by)} }
function Who { $h=[B]::GetForegroundWindow(); if($h -eq $Main){'Blaze'}elseif($ex -and $h -eq $ex){'Explorer (the test''s)'}elseif($form -and $h -eq $form.Handle){'the window over it'}elseif([B]::Front() -eq $P.Id){'another window of Blaze'}else{ "another program ($((Get-Process -Id ([B]::Front()) -EA SilentlyContinue).Name))" } }
# A real key, but never to a window that isn't the test's.
function Tap-Key([int[]]$with,[int]$vk){ $w=Who; if($w -like 'another program*'){ return "not pressed: $w is in front" }; foreach($k in $with){ Real {[B]::RealKey($k,$true)} }; Real {[B]::RealKey($vk,$true)}; Start-Sleep -Milliseconds 40; Real {[B]::RealKey($vk,$false)}; foreach($k in $with){ Real {[B]::RealKey($k,$false)} }; "to $w" }
# Explorer itself, starting at This PC: opening the folder by its name would open whatever file manager somebody has chosen for folders.
function Hwnds { @(foreach($w in @($shell.Windows())){ try{ if($w.HWND){ [long]$w.HWND } }catch{} }) }
function Open-Explorer($dir){ $before=Hwnds; Start-Process explorer.exe '/n,::{20D04FE0-3AEA-1069-A2D8-08002B30309D}'; if(-not (Until { $script:n=@(Hwnds|Where-Object{$before -notcontains $_}); $script:n.Count } 8000)){ throw 'no new Explorer window' }
 if([B]::Cls([IntPtr]$n[0]) -ne 'CabinetWClass'){ throw 'the new window is not from Explorer; it is still open' }; $script:ex=[IntPtr]$n[0]; $script:view=@($shell.Windows())|Where-Object{ try{[long]$_.HWND -eq $n[0]}catch{$false} }|Select-Object -First 1; $script:place=New-Object B+RECT;[void][B]::GetWindowRect($ex,[ref]$script:place)
 $view.Navigate2($dir); if(-not (Until { try{ $view.Document.Folder.Self.Path -eq $dir }catch{$false} } 6000)){ throw 'Explorer does not show the test folder' } }
# The name of a file in the test's Explorer window, as a point on the screen.
function Name-At($n){ $root=[Windows.Automation.AutomationElement]::FromHandle($ex); $li=$root.FindAll('Descendants',(New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ControlTypeProperty),([Windows.Automation.ControlType]::ListItem)))|Where-Object{$_.Current.Name -like "$n*"}|Select-Object -First 1
 if(-not $li){ return }; $e=$li.FindFirst('Descendants',(New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::AutomationIdProperty),'System.ItemNameDisplay')); $r=if($e){$e.Current.BoundingRectangle}else{$li.Current.BoundingRectangle}; if($r.IsEmpty){ return }; [int]($r.Left+[Math]::Min(40,$r.Width/2)); [int]($r.Top+$r.Height/2) }
# To the top of the windows, without taking the keyboard. A window that a script opens can come up behind others.
function Raise($h){ [void][B]::SetWindowPos($h,[IntPtr](-1),0,0,0,0,0x13); [void][B]::SetWindowPos($h,[IntPtr](-2),0,0,0,0,0x13) }
# Explorer's is left of its three buttons: in the middle of a narrow window is the button for a new tab, and that one then shows Home.
function Click-Title($h){ $r=New-Object B+RECT;[void][B]::GetWindowRect($h,[ref]$r); $x=if($ex -and $h -eq $ex){ $r.R-[int](175*[B]::GetDpiForWindow($h)/96) }else{ [int](($r.L+$r.R)/2) }; $y=$r.T+22; if([B]::At($x,$y) -ne $h){ throw 'another window is over the title bar' }; To $x $y; Tap-Mouse; Pump 700 }
