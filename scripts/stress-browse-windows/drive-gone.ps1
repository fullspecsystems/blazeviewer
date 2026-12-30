# A network drive that goes away in the middle of it, and comes back. The drive is a folder of this PC over its own share, so nothing
# is installed and no other computer is asked. Needs a free letter Q: and an account that may use \\localhost\c$.
#   copyto, moveto, copyfrom, movefrom: a film of 2 GB by a Quick Sort key    keys: photo after photo moved with the key held down
#   slides: a slideshow, started among photos that can't be read
#   step: photo by photo, each with its number in it, to see what a photo that can't be read shows    grid: Browse with small pictures
#   film, song: playing from it    photos: the right arrow held    list: Browse opens a folder while it goes    browse: does Browse notice by itself    pdf, zip: open from it
# -Media: a folder with film.mp4 and song.wav (for film, song and the 2 GB ones).
param([ValidateSet('copyto','moveto','copyfrom','movefrom','keys','film','song','photos','list','pdf','zip','step','grid','slides','browse')][string]$Case,[ValidateSet('net','subst')][string]$By='net',[string]$Media=$env:BF_MEDIA,[double]$After=1.5)
. "$PSScriptRoot\common.ps1"
Add-Type -AssemblyName System.Drawing
$drive='Q:'; $null=net use $drive 2>&1; if(-not $LASTEXITCODE -or (Test-Path "$drive\") -or (@(subst) -like "$drive\*")){throw "$drive is in use here"}   # it may be somebody's, and offline
$c="$BF\c-gone-$Case"; if(Test-Path $c){Remove-Item -Recurse -Force $c}
$net="$c\net"; $here="$c\here"; $local="$c\local"; foreach($d in "$net\there","$net\many",$here,$local){$null=New-Item -ItemType Directory -Force $d}
$o=@("== $Case"); $script:on=$false; $script:worst=0

function Share-On { if($By -eq 'subst'){ $r=subst $drive $net 2>&1|Out-String; if($LASTEXITCODE){throw "subst: $r"}; $script:on=$true; return }; $r=net use $drive ("\\localhost\$($c[0])`$"+$net.Substring(2)) /persistent:no 2>&1|Out-String; if($LASTEXITCODE){throw "net use: $r"}; $script:on=$true }
function Share-Off { $t=[Environment]::TickCount64; if($By -eq 'subst'){$null=subst $drive /D 2>&1}else{$null=net use $drive /delete /y 2>&1}; if($LASTEXITCODE){throw 'could not disconnect'}; $script:on=$false; $script:o+="   cut (took $([Environment]::TickCount64-$t) ms), gone: $(-not (Test-Path "$drive\"))" }
# Asks the main thread for an answer all the time. More than a second is a fault.
function Watch([double]$s,$what){ $end=[Environment]::TickCount64+$s*1000; $w=0
 while([Environment]::TickCount64 -lt $end){ $t=[Environment]::TickCount64; $a=[B]::Alive($Main,15000); $ms=[Environment]::TickCount64-$t; if($ms -gt $w){$w=$ms}; if($P.HasExited){throw ("EXITED 0x{0:X8} during: $what" -f $P.ExitCode)}; if(-not $a){throw "HANG over 15 s during: $what"}; Start-Sleep -Milliseconds 20 }
 if($w -gt $script:worst){$script:worst=$w}; $script:o+="   ${what}: slowest answer $w ms$(if($w -gt 1000){'  <== TOO SLOW'})" }
function Hold([int]$key,[double]$s){ $end=[Environment]::TickCount64+$s*1000; $n=0; $w=0; while([Environment]::TickCount64 -lt $end){ [B]::Down($Main,$key,($n -gt 0)); $n++; $t=[Environment]::TickCount64; if(-not [B]::Alive($Main,15000)){throw 'HANG while a key is held'}; $ms=[Environment]::TickCount64-$t; if($ms -gt $w){$w=$ms}; if($P.HasExited){throw ("EXITED 0x{0:X8} with a key held" -f $P.ExitCode)}; Start-Sleep -Milliseconds 33 }; [B]::Up($Main,$key); if($w -gt $script:worst){$script:worst=$w}; $script:o+="   key held for $s s: slowest answer $w ms" }
function Names($in){ @(Get-ChildItem -LiteralPath $in -Force -File|ForEach-Object{"$($_.Name) $($_.Length)"}) -join ', ' }
function Slot($folder,$mode){ "[[quick_sort]]`nfolder = '$folder'`nlabel = `"`"`nmode = `"$mode`"`n" }
function Photo($to,$i){ $b=New-Object Drawing.Bitmap 1200,800; $g=[Drawing.Graphics]::FromImage($b); $r=New-Object Random $i; 1..900|ForEach-Object{ $s=New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb($r.Next(256),$r.Next(256),$r.Next(256))); $g.FillRectangle($s,$r.Next(1200),$r.Next(800),$r.Next(9,90),$r.Next(9,90)); $s.Dispose() }; $g.Dispose(); $b.Save($to,[Drawing.Imaging.ImageFormat]::Jpeg); $b.Dispose() }
# 12 pictures, each copied under many names, with the file's number at its end.
function Photos($in,$n){ 1..12|ForEach-Object{ Photo "$c\p$_.jpg" $_ }; foreach($i in 1..$n){ $b=[IO.File]::ReadAllBytes("$c\p$(1+$i%12).jpg")+[BitConverter]::GetBytes([int]$i); [IO.File]::WriteAllBytes("$in\ph$('{0:000}' -f $i).jpg",$b) } }
function Numbered($in,$n){ $f=New-Object Drawing.Font 'Segoe UI',260; foreach($i in 1..$n){ $b=New-Object Drawing.Bitmap 1200,800; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(40+($i*37)%120,40+($i*71)%120,40+($i*113)%120)); $g.DrawString("$i",$f,[Drawing.Brushes]::White,200,150); $g.Dispose(); $b.Save("$in\ph$('{0:000}' -f $i).jpg",[Drawing.Imaging.ImageFormat]::Jpeg); $b.Dispose() } }
# The film with a box of nothing at its end: 2 GB, and it still plays.
function Big($to){ Copy-Item "$Media\film.mp4" $to; $null=fsutil sparse setflag $to; $f=[IO.File]::Open($to,'Append'); $size=[uint32]2000000000; $h=[BitConverter]::GetBytes($size); [Array]::Reverse($h); $f.Write($h,0,4); $f.Write([Text.Encoding]::ASCII.GetBytes('free'),0,4); $f.Close(); $f=[IO.File]::Open($to,'Open'); $f.SetLength($f.Length+$size-8); $f.Close() }
function Head($f){ $s=[IO.File]::OpenRead($f); $b=New-Object byte[] 50000000; $n=$s.Read($b,0,$b.Length); $s.Close(); "$((Get-Item -LiteralPath $f).Length) $([Convert]::ToHexString([Security.Cryptography.MD5]::HashData([byte[]]$b)))" }
function Start-Here($open,$slots){ $prof="$BF\prof-gone-$Case"; $null=New-Item -ItemType Directory -Force "$prof\BlazeViewer"; Set-Content "$prof\BlazeViewer\settings.toml" $slots; Start-Bf $open "gone-$Case" 2100 1200 }
# Blaze opens without Browse when it's given a file. The sort keys go to the picture, so it's opened only where it's needed.
function Need-Browse { if(-not (Ctl 1)){ $script:o+="   Browse: $(Cmd "*Browse*")"; Find-Bf; if(-not (Wait-Until {Ctl 1})){throw "Browse does not open"} } }
function Go-To($to){ Need-Browse; Go $to }

# Double-clicks the second tile that can be seen whole.
function Dbl-Seen { $q=New-Object B+RECT;[void][B]::GetClientRect($List,[ref]$q); $seen=0; foreach($i in 0..60){ $r=[B]::ItemRect($List,$i,1); if($r.T -ge 0 -and $r.B -le $q.B -and (++$seen) -eq 2){ $x,$y=RowPt $i; $script:o+="      double-click on $([B]::ItemText($List,$i,0))"; [B]::Dbl($List,$x,$y); return } }; throw 'no tile in sight' }

try{
 switch -Regex ($Case){
 '^(copy|move)(to|from)$'{
  $mode=$Matches[1]; $way=$Matches[2]; $other=if($mode -eq 'move'){'copy'}else{'move'}
  Big "$local\big.mp4"; Photo "$local\small.jpg" 3; if($way -eq 'from'){ Move-Item "$local\big.mp4" "$net\big.mp4"; Copy-Item "$local\small.jpg" "$net\small.jpg" }
  Share-On; $src=if($way -eq 'to'){"$local\big.mp4"}else{"$net\big.mp4"}; $open=if($way -eq 'to'){"$local\big.mp4"}else{"$drive\big.mp4"}; $dest=if($way -eq 'to'){"$net\there"}else{$here}; $slot=if($way -eq 'to'){"$drive\there"}else{$here}
  $before=Head $src; Start-Here $open (Slot $slot $mode); Watch 2 'film open'
  [B]::Key($Main,0x31); if(-not (Wait-Until { @(Get-ChildItem $dest -Force -File|Where-Object Length -gt 0).Count } 8000)){throw 'the copy never began'}; Start-Sleep -Milliseconds 150
  $o+="   under way: $(Names $dest)"; Share-Off; $o+="   original right after: $(if((Head $src) -eq $before){'whole'}else{'CHANGED'})"
  Watch 1.2 'just after'; Pic $Main "gone-$Case-1"; Watch 4 'five seconds after'; Pic $Main "gone-$Case-2"; Watch 8 'afterwards'
  $o+="   original: $(if((Test-Path $src) -and (Head $src) -eq $before){'whole'}else{'LOST OR CHANGED'}); at the destination: [$(Names $dest)]"
  Share-On; Watch 6 'drive is back, no key'; Pic $Main "gone-$Case-back"; $o+="      title: $([B]::Text($Main))"; if($way -eq 'to'){ Go-To $local }else{ Go-To "$drive\" }; Watch 1.5 'folder again'; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'small.jpg')); [B]::Dbl($List,$x,$y); Watch 1 'the small photo open'; $script:o+="   Browse away: $(Cmd "*Browse*")"; [B]::Key($Main,0x31); Watch 2.5 'next one'; Pic $Main "gone-$Case-3"
  $o+="   after the next one: [$(Names $dest)], original: $(if((Test-Path $src) -and (Head $src) -eq $before){'whole'}else{'LOST OR CHANGED'})" }
 '^keys$'{
  Photos $local 300; $sum=Snap $local; Share-On; Start-Here "$local\ph001.jpg" (Slot "$drive\there" 'move'); Watch 1.5 'open'
  $end=[Environment]::TickCount64+9000; $cut=$false; $n=0
  while([Environment]::TickCount64 -lt $end){ [B]::Key($Main,0x31); $n++; Start-Sleep -Milliseconds 60; if(-not $cut -and [IO.Directory]::GetFiles("$net\there").Count -ge 12){ Share-Off; $cut=$true; Start-Sleep -Milliseconds 700; Pic $Main 'gone-keys-0' }; if($P.HasExited){throw ("EXITED 0x{0:X8}" -f $P.ExitCode)} }
  $o+="   key pressed $n times, cut in between: $cut"; Watch 6 'afterwards'; Pic $Main 'gone-keys-1'; $a=Snap $local; $b=Snap "$net\there"; $all=@($a.Values)+@($b.Values)|Sort-Object -Unique
  $o+="   300 photos: $($a.Count) here, $($b.Count) there, contents still there: $(@($sum.Values|Where-Object{$_ -in $all}).Count)"; Share-On; Watch 1 'drive is back'; $had=$b.Count; 1..5|ForEach-Object{[B]::Key($Main,0x31); Start-Sleep -Milliseconds 500}; Watch 2 'five more'; Pic $Main 'gone-keys-2'; $a=Snap $local; $b=Snap "$net\there"; $all=@($a.Values)+@($b.Values)|Sort-Object -Unique; $o+="   then $($b.Count-$had) more there, contents still there: $(@($sum.Values|Where-Object{$_ -in $all}).Count), odd names there: $(@($b.Keys|Where-Object{$_ -notmatch '^ph\d+\.jpg$'}).Count)" }
 '^(film|song)$'{
  $f=if($Case -eq 'film'){'film.mp4'}else{'song.wav'}; Copy-Item "$Media\$f" "$net\$f"; Photo "$net\zz.jpg" 4; Photo "$local\small.jpg" 3; Share-On; Start-Here "$drive\$f" ''; Watch 2 'open'; [B]::Key($Main,0x50); Watch 3 'playing'; Pic $Main "gone-$Case-0"
  Share-Off; Watch 3 'just after'; Pic $Main "gone-$Case-1"; Watch 14 'afterwards'; Pic $Main "gone-$Case-2"; [B]::Key($Main,0x27); Watch 2 'right arrow'; [B]::Key($Main,0x25); Watch 2 'left arrow'; [B]::Key($Main,0x50); Watch 3 'play, without the drive'; Pic $Main "gone-$Case-3"
  Share-On; Watch 1 'drive is back'; Go-To "$drive\"; Watch 2 'folder again'; $o+="   rows: $((Get-Rows) -join ', ')"; $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$f)); [B]::Dbl($List,$x,$y); Watch 2 'open again'; [B]::Key($Main,0x50); Watch 3 'playing again'; Pic $Main "gone-$Case-4" }
 '^photos$'{
  Photos "$net\many" 300; Share-On; Start-Here "$drive\many\ph001.jpg" ''; Watch 1 'open'; Hold 0x27 2; Share-Off; Hold 0x27 4; Pic $Main 'gone-photos-1'; Watch 5 'afterwards'; Hold 0x25 3; Pic $Main 'gone-photos-2'
  Share-On; Watch 1 'drive is back'; Hold 0x27 2; Watch 2 'and on'; Pic $Main 'gone-photos-3' }
 '^browse$'{   # does Browse notice by itself that the drive has gone, and that it's back? -By subst: a letter that Windows announces as it does a real drive's
  Photos "$net\many" 300; Photo "$local\mine.jpg" 1; Share-On; Start-Bf "$drive\many" "gone-$Case" 1700 1300; Start-Sleep 2
  function In-Tree { $w=@([B]::Walk($Tree,3000)|Where-Object{$_.Name -like "*$drive*"}); if($w.Count){$w[0].Name}else{'not in the sidebar'} }
  function Until-Rows([scriptblock]$is,$what){ $t=[Environment]::TickCount64; $n=0; do{ $n=[B]::Send($List,0x1004,0,0); if($n -is [long] -and (& $is $n)){ $script:o+="   ${what}: $n rows after $([Environment]::TickCount64-$t) ms"; return }; Start-Sleep -Milliseconds 30 }while([Environment]::TickCount64-$t -lt 9000); $script:o+="   ${what}: STILL $n rows after 9 s" }
  $o+="   first: $([B]::Send($List,0x1004,0,0)) rows; $(In-Tree)"
  foreach($k in 1,2){ Share-Off; Until-Rows {$args[0] -ne 300} 'gone'; Watch 1.5 'after it went'; $o+="      $(In-Tree)"; Pic $Main "gone-browse-$By-$k"; Share-On; Until-Rows {$args[0] -eq 300} 'back'; Watch 1.5 'after it came back'; $o+="      $(In-Tree)"; Pic $Main "gone-browse-$By-$k-back" }
  Go-To $local; Watch 1.5 'another folder'; Share-Off; Start-Sleep 3; $o+="   gone while elsewhere: $(In-Tree)"; Share-On; Start-Sleep 3; $o+="   back while elsewhere: $(In-Tree)"; $o+="   rows here: $((Get-Rows) -join ', ')" }
 '^list$'{
  Photos "$net\many" 300; Photo "$local\small.jpg" 3; Share-On; Start-Here "$local\small.jpg" ''; Watch 1 'open'
  foreach($d in 0,60,150,400,1000,2500){ if(-not $on){Share-On}; Go-To "$drive\many"; Start-Sleep -Milliseconds $d; $n=[B]::Send($List,0x1004,0,0); Share-Off; Watch 3 "cut $d ms after opening ($n rows)"; $o+="      rows then: $([B]::Send($List,0x1004,0,0))"; if($d -in 0,1000){Pic $Main "gone-list-$d"}; Go-To $local; Watch 1 'back to a folder here'; $o+="      rows here: $((Get-Rows) -join ', ')" }
  Share-On; Go-To "$drive\many"; Watch 3 'drive is back'; $o+="   rows: $([B]::Send($List,0x1004,0,0))"; Pic $Main 'gone-list-back' }
 '^step$'{
  Numbered "$net\many" 300; Share-On; Start-Here "$drive\many\ph001.jpg" ''; Watch 1 'open'; [B]::Key($Main,0x27); Watch 1 'photo 2'; Share-Off; Pic $Main 'gone-step-0'
  Hold 0x27 3; Pic $Main 'gone-step-1'; Watch 1 'let go'; Pic $Main 'gone-step-2'; foreach($k in 1..90){ [B]::Key($Main,0x27); Start-Sleep -Milliseconds 60; if([B]::Text($Main) -match '\((\d+)/' -and [int]$Matches[1] -in 120..200){break} }; Watch 1 'one by one, into the middle'; $o+="      title: $([B]::Text($Main))"; Pic $Main 'gone-step-3'; [B]::Key($Main,0x27); Watch 1.5 'right arrow'; $o+="      title: $([B]::Text($Main))"; Pic $Main 'gone-step-4'
  Share-On; Watch 4 'drive is back, no key'; $o+="      title: $([B]::Text($Main))"; Pic $Main 'gone-step-5'; [B]::Key($Main,0x25); Watch 1.2 'left arrow'; Pic $Main 'gone-step-6'; [B]::Key($Main,0x27); Watch 1.2 'right arrow'; Pic $Main 'gone-step-7'; function T($w){ $script:o+="      ${w}: $([B]::Text($Main))" }; T 'left and right again'
  foreach($k in 1..60){ [B]::Key($Main,0x27); Start-Sleep -Milliseconds 40 }; Watch 1 '60 further'; T 'there'; foreach($k in 1..60){ [B]::Key($Main,0x25); Start-Sleep -Milliseconds 40 }; Watch 1.5 'and 60 back'; T 'back again'; Pic $Main 'gone-step-8'
  Start-Sleep -Seconds 3; T '3 s later'; [B]::Key($Main,0x74); Watch 2 'F5'; T 'after F5'; Need-Browse; Go-To "$drive\many"; Watch 1.5 'its folder in Browse'; $x,$y=RowPt 5; [B]::Dbl($List,$x,$y); Watch 1.5 'opened from there'; T 'opened ph006 in Browse' }
 '^slides$'{
  Numbered "$net\many" 300; Share-On; Start-Here "$drive\many\ph001.jpg" ''; Watch 1 'open'; Share-Off; foreach($k in 1..119){ [B]::Key($Main,0x27); Start-Sleep -Milliseconds 40 }; Watch 1 'in the middle'; $o+="      title: $([B]::Text($Main))"; $o+="   $(Cmd '*Slideshow*')"
  foreach($k in 1..8){ Watch 1 "second $k"; $o+="      title: $([B]::Text($Main))"; if($k -in 1,3,5,7){ Pic $Main "gone-slides-$k" } }; Share-On; Watch 4 'drive is back, no key'; $o+="      title: $([B]::Text($Main))"; Pic $Main 'gone-slides-back' }
 '^grid$'{
  Numbered "$net\many" 300; Photo "$local\small.jpg" 3; Share-On; Start-Here "$local\small.jpg" ''; Need-Browse; $o+="   $(Cmd '*Browse as Grid*')"; Find-Bf
  foreach($d in 100,350,900){ if(-not $on){Share-On}; Go-To "$drive\many"; Start-Sleep -Milliseconds $d; Share-Off; Watch 2.5 "cut $d ms after opening"; Pic $Main "gone-grid-$d"; [B]::Post($List,0x115,3,0); [B]::Post($List,0x115,3,0); Watch 1.5 'scrolled'; if($d -eq 900){ Pic $Main 'gone-grid-scrolled'; Dbl-Seen; Watch 1.2 'a photo that is gone, double-clicked'; $o+="      title: $([B]::Text($Main))"; Pic $Main 'gone-grid-click'; [B]::Key($List,0x74); Watch 1.5 'F5'; Pic $Main 'gone-grid-f5' }; Go-To $local; Watch 1 'back to a folder here' }
  Share-On; Go-To "$drive\many"; Watch 3 'drive is back'; Dbl-Seen; Watch 1.2 'the same with the drive there'; $o+="      title: $([B]::Text($Main))"; Pic $Main 'gone-grid-back'; $o+="   $(Cmd '*Browse as List*')" }
 '^(pdf|zip)$'{
  Photo "$net\zz.jpg" 4; if($Case -eq 'zip'){ Photos "$net\many" 300; Add-Type -AssemblyName System.IO.Compression.FileSystem; [IO.Compression.ZipFile]::CreateFromDirectory("$net\many","$net\a.zip",'NoCompression',$false); $f='a.zip' }else{
   $f='a.pdf'; $n=400; $s=New-Object Text.StringBuilder; $at=@(); $add={ param($t) $script:at2+=$s.Length; $null=$s.Append($t) }; $script:at2=@(); $null=$s.Append("%PDF-1.4`n"); & $add "1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj`n"; & $add "2 0 obj<</Type/Pages/Count $n/Kids[$((0..($n-1)|ForEach-Object{"$(4+2*$_) 0 R"}) -join ' ')]>>endobj`n"; & $add "3 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj`n"
   foreach($i in 0..($n-1)){ & $add "$(4+2*$i) 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 600 800]/Resources<</Font<</F 3 0 R>>>>/Contents $(5+2*$i) 0 R>>endobj`n"; $t="BT /F 90 Tf 60 500 Td (Page $($i+1)) Tj ET`n"+("0 0 m 600 800 l S`n"*400); & $add "$(5+2*$i) 0 obj<</Length $($t.Length)>>stream`n${t}endstream endobj`n" }
   $x0=$s.Length; $null=$s.Append("xref`n0 $($at2.Count+1)`n0000000000 65535 f `n"); $at2|ForEach-Object{$null=$s.Append(('{0:0000000000} 00000 n ' -f $_)+"`n")}; $null=$s.Append("trailer<</Size $($at2.Count+1)/Root 1 0 R>>`nstartxref`n$x0`n%%EOF`n"); [IO.File]::WriteAllText("$net\a.pdf",$s.ToString(),[Text.Encoding]::ASCII) }
  $o+="   $f is $([int]((Get-Item "$net\$f").Length/1MB)) MB"; Share-On; Start-Here "$drive\$f" ''; Watch 1.5 'open'; if($Case -eq 'pdf'){ [B]::Key($Main,0x50); Watch 1.5 'its pages' }; Pic $Main "gone-$Case-0"; Hold 0x27 1; Share-Off; Hold 0x27 4; Pic $Main "gone-$Case-1"; Watch 4 'afterwards'; Pic $Main "gone-$Case-2"; Hold 0x25 2; Share-On; Watch 1 'drive is back'; Hold 0x27 2; Watch 1.5 'and on'; Pic $Main "gone-$Case-3" }
 } }catch{$o+="script: $($_.Exception.Message) $(($_.ScriptStackTrace -split "`n"|Select-Object -First 3|ForEach-Object{$_ -replace "C:.*\\"}) -join " < ") at: $($_.InvocationInfo.Line.Substring([Math]::Max(0,$_.InvocationInfo.OffsetInLine-1)).Split(";")[0])"}
finally{ if($P){$o+=(Stop-Bf) -join ' '}; if($on){ if($By -eq 'subst'){$null=subst $drive /D 2>&1}else{$null=net use $drive /delete /y 2>&1} }; $e=Get-Content "$BF\gone-$Case.err" -EA SilentlyContinue|Where-Object{$_ -match 'panick|failed|error'}|Select-Object -Last 6; if($e){$o+="   log: $($e -join ' // ')"}; $o+="slowest answer of all: $worst ms"; $o -join "`n" }
