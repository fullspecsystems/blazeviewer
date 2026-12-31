# Somebody updates from an older version: does Blaze keep what they had? The profile is written by the older version itself (BF_OLD: its blazeviewer.exe), then opened with BF_EXE.
#   first: a photo, the window moved, closed. With the new version: the window's place, Browse closed, and how it opens with a photo, a folder and nothing. The same in a new profile
#   settings: every setting of 0.11.2 on something else than usual. Which of them are lost or changed once the new version has saved?
#   back: the new version's profile opened with the older one again, and once more with the new one
#   begin: where Browse begins with nothing to open, after a photo, after Ctrl+B, and with a folder of one's own for Open
#   keys: a keymap.toml as 0.11.2 saves it, with keys of somebody's own on what 0.12 uses now (F2, Ctrl+B, Ctrl+L, Alt+R, 8). What do the menus say, and what do the keys do?
param([ValidateSet('first','settings','back','begin','keys')][string]$Case='first')
. "$PSScriptRoot\common.ps1"; if(-not $env:BF_OLD){ throw 'Set BF_OLD to the older blazeviewer.exe' }; $New=$env:BF_EXE; $Old=$env:BF_OLD
$name="from-older-$Case-$PID"; $top="$BF\c-$name"; $clock=[Diagnostics.Stopwatch]::StartNew(); $bad=0; $n=0
function Note($t){ [Console]::WriteLine($t); Add-Content "$BF\$name.log" "$([int]$clock.ElapsedMilliseconds) $t" }
function Expect($what,$ok,$got){ if($ok){ Note "   right: $what ($got)" }else{ $script:bad++; Note "   WRONG: $what`n      $got" } }
# Nothing in the profile is touched, and Blaze opens as it would for a person, except that it's muted and has a window of its own.
function Start-As($exe,$prof,[string[]]$with){ $script:n++; $env:APPDATA=$prof; $env:LOCALAPPDATA=$prof; $null=New-Item -ItemType Directory -Force $prof
 $script:P=Start-Process $exe -ArgumentList (@('--new-window','--mute')+@($with|Where-Object{$_}|ForEach-Object{ "`"$_`"" })) -PassThru -RedirectStandardError "$BF\$name-$n.err" -RedirectStandardOutput "$BF\$name-$n.out"; $null=$P.Handle; $script:Main=[IntPtr]::Zero
 for($i=0;$i -lt 80 -and $Main -eq [IntPtr]::Zero -and -not $P.HasExited;$i++){ Start-Sleep -Milliseconds 125; $script:Main=[B]::Top($P.Id,'Window Class') }; if($Main -eq [IntPtr]::Zero){ throw "no window (exited: $($P.HasExited))" }; Start-Sleep -Milliseconds 1500; [B]::Open($P.Id); Find-Bf }
function Where-Is { $r=New-Object B+RECT; [void][B]::GetWindowRect($Main,[ref]$r); "$($r.L),$($r.T) $($r.R-$r.L)x$($r.B-$r.T)" }
# Ctrl+B as a key, and through the menu if the key got lost, which happens to a posted key with Ctrl now and then.
function Open-Browse { [void][B]::CtrlKey($Main,$Main,0x42); Start-Sleep 2; Find-Bf; if(-not (Browse-Open)){ Note "      (the posted Ctrl+B got lost: $(Cmd 'View>Browse*'))"; Find-Bf } }
function Browse-Open { $Pane -ne [IntPtr]::Zero -and [B]::IsWindowVisible($Pane) }
function Close-It { End-Bf|Where-Object{ $_ -notlike 'before close*' -and $_ -notlike 'Blaze used*' -and $_ -notlike 'closed after*0x00000000' }|ForEach-Object{ Note "   $_" } }
function Say($what){ Find-Bf; $b=Browse-Open; Pic $Main "$name-$n"; Note "   ${what}: title '$([B]::Text($Main))', window $(Where-Is), Browse open $b$(if($b){", rows $(@(Get-Rows|Select-Object -First 5) -join ' | ')"})"; $b }
# Every value of a settings file, as section.name = text.
function Values($f){ $o=[ordered]@{}; $s=''; $k=0; foreach($l in Get-Content -LiteralPath $f){ if($l -match '^\s*\[\[(.+)\]\]'){ $s="$($Matches[1])#$k."; $k++ }elseif($l -match '^\s*\[(.+)\]'){ $s="$($Matches[1])." }elseif($l -match '^\s*([\w-]+)\s*=\s*(.+?)\s*$'){ $o["$s$($Matches[1])"]=$Matches[2] } }; $o }
try{ Note "== from $(Split-Path (Split-Path $Old) -Leaf) to $(Split-Path (Split-Path $New) -Leaf), $Case"; $null=New-Item -ItemType Directory "$top\Trip","$top\Portraits","$top\Later"
 foreach($i in 1..4){ $b=New-Object Drawing.Bitmap 640,420; $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(30+$i*40,120,170)); $g.DrawString("$i",(New-Object Drawing.Font 'Segoe UI',90),[Drawing.Brushes]::White,40,60); $g.Dispose(); $b.Save("$top\Trip\p$i.png"); $b.Dispose() }; $prof="$BF\prof-$name"; $toml="$prof\BlazeViewer\settings.toml"
 switch($Case){
  'first'{ Start-As $Old $prof "$top\Trip\p2.png"; [void][B]::SetWindowPos($Main,[IntPtr]::Zero,240,180,1500,1000,0x14); Start-Sleep 1; $was=Where-Is; $null=Say 'the older version, a photo'; Close-It; Note "   it leaves: $((Get-ChildItem $prof -Recurse -File|ForEach-Object{ $_.FullName.Substring($prof.Length+1) }) -join ', ')"; if(Test-Path $toml){ Note "      $((Get-Content $toml) -join '; ')" }
   Start-As $New $prof "$top\Trip\p2.png"; $b=Say 'the new version, the photo'; Expect 'the window is where it was' ((Where-Is) -eq $was) "$(Where-Is), before $was"; Expect 'only the photo' (-not $b) "Browse open $b"; Close-It
   Start-As $New $prof ''; $b=Say 'nothing to open'; Expect 'Browse is closed for somebody from an older version' (-not $b) "Browse open $b"; Open-Browse; $b=Say 'Ctrl+B'; Expect 'Ctrl+B opens Browse' $b "Browse open $b"; Close-It
   Start-As $New $prof ''; $b=Say 'left open, then nothing to open'; Expect 'Browse is open' $b "Browse open $b"; Close-It
   Start-As $New $prof "$top\Trip\p2.png"; $b=Say 'left open, then a photo'; Expect 'only the photo' (-not $b) "Browse open $b"; Close-It
   Start-As $New $prof "$top\Trip"; $b=Say 'left open, then a folder'; Expect 'Browse is open' $b "Browse open $b"; Close-It
   Start-As $New "$prof-new" ''; $b=Say 'a new profile, nothing to open'; Expect 'Browse is open for somebody new' $b "Browse open $b"; Close-It
   Start-As $New "$prof-new2" "$top\Trip\p2.png"; $b=Say 'a new profile, a photo'; Expect 'only the photo' (-not $b) "Browse open $b"; Close-It }
  'keys'{ function Menus { $o=[ordered]@{}; foreach($m in 'File','Edit','View','Go','Image','Playback','Help'){ foreach($i in [B]::BarItems($Main,$m)){ $a,$k=$i.Replace('&','') -split "`t"; if($a){ $o["$m>$a"]="$k" } } }; $o }
   function Prepare($prof,$own){ $null=New-Item -ItemType Directory -Force "$prof\BlazeViewer"; Set-Content "$prof\BlazeViewer\settings.toml" "browse_open = false`n`n[[quick_sort]]`nfolder = '$top\Portraits'`nlabel = ''`nmode = 'move'`n`n[[quick_sort]]`nfolder = '$top\Later'`nlabel = ''`nmode = 'move'"; if($null -ne $own){ $t=Get-Content "$PSScriptRoot\keymap-0.11.2.toml" -Raw; foreach($k in $own.Keys){ $u=[regex]::Replace($t,"(?ms)^$k = \[.*?\]","$k = $($own[$k])"); if($u -eq $t){ throw "no $k in the key file" }; $t=$u }; Set-Content "$prof\BlazeViewer\keymap.toml" $t } }
   function Files { "Trip: $(@(Get-ChildItem "$top\Trip").Name -join ' '), Portraits: $(@(Get-ChildItem "$top\Portraits").Name -join ' '), Later: $(@(Get-ChildItem "$top\Later").Name -join ' ')" }
   # The new keys, pressed: does a file dialog, a panel or a check come?
   function Press-New($who){ $r=[ordered]@{}; $null=[B]::Chord($Main,$Main,'C',0x4F); $r['Ctrl+O opens the file dialog']=[bool](Wait-Until { [B]::Top($P.Id,'#32770') -ne [IntPtr]::Zero } 4000); $d=[B]::Top($P.Id,'#32770'); if($d -ne [IntPtr]::Zero){ [B]::Post($d,0x111,2,0); $null=Wait-Until { [B]::Top($P.Id,'#32770') -eq [IntPtr]::Zero } 4000 }; Start-Sleep -Milliseconds 500
     foreach($k in @('Ctrl+I','C',0x49),@('Ctrl+E','C',0x45),@('Ctrl+K','C',0x4B),@('F1','',0x70)){ Pic $Main "$name-$who-before"; if($k[1]){ $null=[B]::Chord($Main,$Main,$k[1],$k[2]) }else{ [B]::Key($Main,$k[2]) }; Start-Sleep -Milliseconds 1200; Pic $Main "$name-$who-$($k[0] -replace '\W')"; $a=[Drawing.Bitmap]::FromFile("$BF\$name-$who-before.png"); $b=[Drawing.Bitmap]::FromFile("$BF\$name-$who-$($k[0] -replace '\W').png"); $c=0; for($x=20;$x -lt $a.Width-20;$x+=9){ for($y=140;$y -lt $a.Height-20;$y+=9){ if($a.GetPixel($x,$y).ToArgb() -ne $b.GetPixel($x,$y).ToArgb()){ $c++ } } }; $a.Dispose(); $b.Dispose(); $r["$($k[0]) shows something"]=$c -gt 40 }; $r }
   Prepare "$prof-none" $null; Start-As $New "$prof-none" "$top\Trip\p2.png"; $plain=Menus; $n0=Press-New 'new'; Note "   in a new profile: $(($n0.Keys|ForEach-Object{ "${_}: $($n0[$_])" }) -join ', ')"; Close-It; Note "   $($plain.Count) menu items, $(@($plain.Values|Where-Object{$_}).Count) with a key"
   $sets=[ordered]@{ 'as saved, F2 is the only own key'=@{}; 'own keys on what is used now'=[ordered]@{ slideshow='["S", "Ctrl+B"]'; copy_text='["Ctrl+L"]'; open_parent='["Alt+Up", "Alt+R"]'; scale_fill='["F9"]'; describe='["Ctrl+0"]'; quick_sort_2='["Q"]'; go_to_first='["Home", "End"]' } }; $z=0
   foreach($w in $sets.Keys){ $z++; Prepare "$prof-$z" $sets[$w]; Start-As $New "$prof-$z" "$top\Trip\p2.png"; $m=Menus; Note "   == $w"; foreach($k in $plain.Keys){ if($m[$k] -ne $plain[$k]){ Note "      ${k}: '$($m[$k])', in a new profile '$($plain[$k])'" } }; foreach($k in $m.Keys){ if($null -eq $plain[$k]){ Note "      only here: $k '$($m[$k])'" } }
    if($z -eq 1){ [B]::Key($Main,0x71); Start-Sleep 1; Expect 'F2 still goes to the first photo' ([B]::Text($Main) -like 'p1.png*') "title '$([B]::Text($Main))', a question open: $([bool](Dialog))" }else{ $null=[B]::Chord($Main,$Main,'C',0x42); Start-Sleep 1; Find-Bf; Expect "Ctrl+B is still the slideshow" (-not (Browse-Open)) "Browse open $(Browse-Open)"; Pic $Main "$name-ctrl-b"; $null=[B]::Chord($Main,$Main,'C',0x42); Start-Sleep -Milliseconds 500 }
    $f=Files; [B]::Key($Main,0x31); Start-Sleep 1; Expect 'the number 1 alone moves nothing' ((Files) -eq $f) (Files); $null=[B]::Chord($Main,$Main,'S',0x31); Start-Sleep 1; Expect 'Shift+1 files the photo' ((Files) -ne $f) (Files); $f=Files; if($z -eq 2){ [B]::Key($Main,0x51); Start-Sleep 1; Expect 'Q, their own key, files the photo' ((Files) -ne $f) (Files) }; if($z -eq 1){ $n1=Press-New 'updated'; foreach($k in $n1.Keys){ Expect "as in a new profile: $k" ($n1[$k] -eq $n0[$k]) "$($n1[$k]), in a new profile $($n0[$k])" } }; Close-It } }
  'begin'{ $last={ $l=(Get-Content $toml -EA SilentlyContinue|Where-Object{$_ -match '^(last_folder|picker_dir|browse_open)'}) -join '; '; Note "      in the file: $l" }
   Start-As $Old $prof "$top\Trip\p2.png"; Close-It; & $last; Start-As $New $prof ''; $null=Say 'nothing to open'; Open-Browse; $null=Say 'Ctrl+B'; & $last; Close-It; & $last
   # Meant so: it never shows where somebody was last, unless they chose a folder for Open themselves.
   foreach($k in 1,2){ Start-As $New $prof ''; Start-Sleep 1; $null=Say "start $k with nothing, Browse left open"; Expect 'Browse doesn''t show where somebody was last' ('p1.png' -notin @(Get-Rows)) "$(@(Get-Rows|Select-Object -First 3) -join ' | ')"; Close-It; & $last }
   Start-As $New $prof "$top\Trip\p2.png"; Close-It; & $last; Start-As $New $prof ''; Start-Sleep 1; $null=Say 'after a photo with the new version, nothing to open'; Expect 'Browse doesn''t show where somebody was last' ('p1.png' -notin @(Get-Rows)) "$(@(Get-Rows|Select-Object -First 3) -join ' | ')"; Close-It; & $last
   $t=@(Get-Content $toml|Where-Object{$_ -notmatch '^(last_folder|picker_dir)'}); Set-Content $toml ((@("picker_dir = '$top\Trip'")+$t) -join "`n"); Start-As $New $prof ''; Start-Sleep 1; $null=Say 'with a folder of its own for Open'; Expect 'Browse begins there' ('p1.png' -in @(Get-Rows)) "$(@(Get-Rows|Select-Object -First 3) -join ' | ')"; Close-It; & $last }
  {$_ -in 'settings','back'}{ $null=New-Item -ItemType Directory -Force "$prof\BlazeViewer"; $q={ param($p) "'$p'" }
   Set-Content $toml @"
# a comment of somebody's own
fullscreen = false
startup_mode = "windowed"
esc_fullscreen = "leave"
copy_photo = "with_file"
passing_date = "iso"
recursive = false
show_archives = false
show_audio = false
play_folder = true
start_speed = 3.0
ramp_secs = 2.0
max_advance_rate = 30
hold_delay_ms = 400
scroll_action = "zoom"
scale_mode = "fill"
full_res_radius = 2
appearance_mode = "light"
accent_source = "custom"
accent_custom = [200, 40, 90]
info_line_align = "right"
show_image_info = true
glass_toolbar = false
show_toolbar = true
info_show_folder = true
info_show_filename = true
info_show_resolution = false
info_show_codec = false
letterbox = [40, 10, 60]
letterbox_light = [200, 220, 200]
panel_opacity = 70
model_color = [10, 20, 30]
model_cut_color = [30, 20, 10]
model_spin_rpm = 9.0
slideshow_interval_secs = 7.0
slideshow_motion = true
deinterlace = false
movie_night_mode = true
sound_picture = "spectrogram"
continuous_episodes = true
cursor_auto_hide = "always"
picker_dir = '$top\Trip'
mute_live_audio = true
subtitles = true
forced_subtitles = false
describe_backend = "local_endpoint"
describe_endpoint = "http://localhost:9/v1"
describe_model = "made-up"
speak_descriptions = true
describe_prompt = "In one sentence."
describe_max_tokens = 256
something_unknown = 5

[window]
x = 300
y = 200
w = 1400
h = 900

[subtitle_style]
size_pct = 7.0

[export]
format = "jpeg"
jpeg_quality = 71
size = "long 2048"

[[quick_sort]]
folder = '$top\Portraits'
label = "Portraits"
mode = "move"

[[quick_sort]]
folder = '$top\Later'
label = ""
mode = "copy"
"@
   Start-As $Old $prof "$top\Trip\p2.png"; $null=Say 'the older version with these settings'; $a=Values $toml; [void][B]::SetWindowPos($Main,[IntPtr]::Zero,320,220,1500,1000,0x14); Start-Sleep 1; Close-It; $a1=Values $toml; $d=@($a.Keys|Where-Object{ $a1[$_] -ne $a[$_] }); Note "   the older version itself changed: $(($d|ForEach-Object{ "$_ $($a[$_]) -> $($a1[$_])" }) -join '; ')"; Copy-Item $toml "$BF\$name-old.toml"; $notice=(Get-Content "$BF\$name-1.err" -EA SilentlyContinue|Select-Object -First 5) -join ' / '; if($notice){ Note "      it says: $notice" }
   Start-As $New $prof "$top\Trip\p2.png"; $null=Say 'the new version'; Open-Browse; $null=Say 'Ctrl+B'; Close-It; $a2=Values $toml; $d=@($a1.Keys|Where-Object{ $a2[$_] -ne $a1[$_] -and $_ -notlike 'window.*' }); Expect 'nothing is lost or changed' ($d.Count -eq 0) "$($a1.Count) values; $(($d|ForEach-Object{ "$_ $($a1[$_]) -> $($a2[$_])" }) -join '; ')"; Note "      new ones: $((@($a2.Keys|Where-Object{ $null -eq $a1[$_] })|ForEach-Object{ "$_ = $($a2[$_])" }) -join '; ')"; Expect 'the comment stays' ((Get-Content $toml -Raw) -like "*a comment of somebody's own*") (Get-Content $toml -TotalCount 1)
   if($Case -eq 'back'){ Start-As $Old $prof "$top\Trip\p2.png"; $null=Say 'the older version again'; [void][B]::SetWindowPos($Main,[IntPtr]::Zero,300,200,1450,950,0x14); Start-Sleep 1; Close-It; $a3=Values $toml; $d=@($a2.Keys|Where-Object{ $a3[$_] -ne $a2[$_] -and $_ -notlike 'window.*' }); Expect 'the older version leaves everything' ($d.Count -eq 0) "$(($d|ForEach-Object{ "$_ $($a2[$_]) -> $($a3[$_])" }) -join '; ')"; Start-As $New $prof ''; $null=Say 'and the new one again'; Close-It } }
 }
}catch{ $bad++; Note "   SCRIPT BROKEN: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))"; if($P -and -not $P.HasExited){ Close-It } }finally{ Note "$bad wrong" }
