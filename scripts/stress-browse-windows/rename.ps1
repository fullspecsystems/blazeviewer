param([string]$Only)
. "$PSScriptRoot\common.ps1"
$c="$BF\c-ren2-$Only"; & "$PSScriptRoot\corpus.ps1" -At $c -Big 0; $d="$c\bf_a"
function RC($h,$x,$y){[B]::Post($h,0x204,2,[B]::XY($x,$y));[B]::Post($h,0x205,0,[B]::XY($x,$y))}
function Open-Field($name){ $row=[array]::IndexOf(@(Get-Rows),$name); $x,$y=RowPt $row; [B]::Click($List,$x,$y);Start-Sleep -Milliseconds 300; RC $List $x $y; $null=Menu-Pick 'Rename'; "   field for $name $(Wait-Until {(Field $List) -ne [IntPtr]::Zero}) '$([B]::Text((Field $List)))'" }
function State { $f=Field $List;$t=Field $Tree; "   list field: $(if($f -ne [IntPtr]::Zero){[B]::Text($f)}else{'none'}); tree field: $(if($t -ne [IntPtr]::Zero){[B]::Text($t)}else{'none'})" }
Start-Bf $d "ren2-$Only" 2100 1600
try{
if($Only -eq 1){"1. nothing typed, then Rename on another"; $s=Snap $c; Open-Field 'pic03.png'; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'pic06.png')); RC $List $x $y; $null=Menu-Pick 'Rename'; Start-Sleep -Milliseconds 900; State; "   $(Changed $s (Snap $c))"; Shot-Bf 'ren2-1'
$f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x1B);Start-Sleep -Milliseconds 400}}
if($Only -eq 2){"2. typed, then a click on another row"; $s=Snap $c; Open-Field 'pic04.png'; [B]::SetText((Field $List),'FOR-04.png'); $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'pic08.png')); [B]::Click($List,$x,$y); Start-Sleep -Milliseconds 900; State; "   $(Changed $s (Snap $c))"; Shot-Bf 'ren2-2'
$f=Field $List; if($f -ne [IntPtr]::Zero){"   then Return in the field"; [B]::Key($f,0x0D);Start-Sleep -Milliseconds 700; State; "   $(Changed $s (Snap $c))"}}
if($Only -eq 3){"3. typed, then the folder changes underneath"; $s=Snap $c; Open-Field 'pic05.png'; [B]::SetText((Field $List),'FOR-05.png'); [IO.File]::Copy("$d\pic01.png","$d\aaa-new.png"); Start-Sleep -Milliseconds 2500; State; $f=Field $List; if($f -ne [IntPtr]::Zero){[B]::Key($f,0x0D);Start-Sleep -Milliseconds 700}; State; "   $(Changed $s (Snap $c))"}
if($Only -eq 4){"4. sidebar: typed for one folder, then Rename on another"; $s=Snap $c; $null=[B]::Send($Tree,0x1114,0,([B]::TreeItems($Tree)|Where-Object Name -eq "bf_empty"|Select-Object -First 1).H); Start-Sleep -Milliseconds 300; $items=[B]::TreeItems($Tree); "   tree: $(($items|ForEach-Object{$_.Name}) -join ' | ')"
$ia=$items|Where-Object Name -eq 'bf_b'|Select-Object -First 1; $ib=$items|Where-Object Name -eq 'bf_empty'|Select-Object -First 1
if($ia -and $ib){ [B]::Post($Tree,0x204,2,[B]::XY($ia.X,$ia.Y)); "   menu: $(Menu-Pick 'Rename')"; "   field $(Wait-Until {(Field $Tree) -ne [IntPtr]::Zero})"; [B]::SetText((Field $Tree),'FOR-FOLDER-B'); [B]::Post($Tree,0x204,2,[B]::XY($ib.X,$ib.Y)); "   menu: $(Menu-Pick 'Rename')"; Start-Sleep -Milliseconds 1200; State; "   $(Changed $s (Snap $c))"; Shot-Bf 'ren2-4' }}
}finally{Stop-Bf}
