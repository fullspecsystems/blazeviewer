# How large folders are, in Browse's Size column (#365). Every folder is made up here, so its right size is known, and nothing is asked of Blaze but the list.
#   numbers: hidden files, empty folders, a compressed folder, hard links, a second stream, very long paths, names that end in a dot, a file over 4 GB (sparse), a folder that may not be read, names like Acme.ClassLibrary
#   links: junctions to the folder above, to a large folder elsewhere, to a whole drive, to nowhere, and to a folder on a "subst" drive. None is followed or counted
#   drive: the same folders seen through a "subst" drive, which is then taken away while a large folder is added up
#   cloud: a cloud drive of our own (cloud.cs): files and folders that are only names here. Their sizes count where they are known, and nothing is fetched
#   ask: "Calculate size" in the row menu, for one folder, several with a file, one that may not be read whole, a library, one that's only in the cloud, a folder in a ZIP, and a large one (from sizes-busy.ps1) with Up pressed meanwhile. What Blaze says is in the pictures
#   share: this PC's own drive as a share: no size by itself, and with Calculate size
param([ValidateSet('numbers','links','drive','cloud','ask','share')][string]$Part='numbers',[string]$Without='',[int]$Files=30000,[string]$Letter='Q')
. "$PSScriptRoot\common.ps1"
Add-Type -TypeDefinition @'
using System;using System.IO;using System.Text;using System.Threading.Tasks;using System.Runtime.InteropServices;
public static class Fx{
 [DllImport("shlwapi.dll",CharSet=CharSet.Unicode)]static extern IntPtr StrFormatKBSizeW(long n,StringBuilder b,uint c);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]static extern bool CreateDirectoryW(string p,IntPtr s);
 public static string KB(long n){var b=new StringBuilder(64);StrFormatKBSizeW(n,b,64);return b.ToString();}
 public static void Dir(string p){if(!CreateDirectoryW(@"\\?\"+p,IntPtr.Zero))throw new System.ComponentModel.Win32Exception();}
 public static long Many(string at,int files,int folders,int bytes){for(int d=0;d<folders;d++)Directory.CreateDirectory(Path.Combine(at,"part "+d.ToString("000")));var b=new byte[bytes];
  Parallel.For(0,files,new ParallelOptions{MaxDegreeOfParallelism=4},i=>File.WriteAllBytes(Path.Combine(at,"part "+(i%folders).ToString("000"),"file "+i.ToString("000000")+".txt"),b));return (long)files*bytes;}
}
'@
$name="sizes-$Part-$PID"; $top="$BF\c-$name"; $null=New-Item -ItemType Directory $top; $clock=[Diagnostics.Stopwatch]::StartNew(); $bad=0; $right=[ordered]@{}; $denied=$null; $drive=$false; $cloud=$false
function Note($t){ [Console]::WriteLine($t); Add-Content "$BF\$name.log" "$([int]$clock.ElapsedMilliseconds) $t" }
function Expect($what,$ok,$got){ if($ok){ Note "   right: $what ($got)" }else{ $script:bad++; Note "   WRONG: $what`n      $got" } }
function Put($at,[int]$bytes){ $null=New-Item -ItemType Directory -Force (Split-Path $at); [IO.File]::WriteAllBytes($at,[byte[]]::new($bytes)) }
# Which column says the size: the one that has "KB" for a file.
function Size-Column($file){ $i=[array]::IndexOf(@(Get-Rows),$file); foreach($c in 1..6){ if([B]::ItemText($List,$i,$c) -like '*KB'){ return $c } }; throw "no size for $file in any column" }
function Size-Of($n){ $i=[array]::IndexOf(@(Get-Rows),$n); if($i -lt 0){ return "no row $n" }; [B]::ItemText($List,$i,$SizeAt) }
# Calculate size about these rows (a+b+c), and pictures of what Blaze says.
function Ask($what){ $rows=$what -split '\+'; $k=0; foreach($r in $rows){ $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),$r)); if($k++){ [B]::Click($List,$x,$y,8) }else{ [B]::Click($List,$x,$y) }; Start-Sleep -Milliseconds 500 }; [B]::Post($List,0x204,2,[B]::XY($x,$y)); [B]::Post($List,0x205,0,[B]::XY($x,$y)); $m=Menu-Pick 'Calculate size*'; Start-Sleep -Milliseconds 450; $f="$name-ask-$($what -replace '\W','-')"; Pic $Main $f; Start-Sleep -Milliseconds 500; Note "   ${what}: $m; in the list: $(($rows|ForEach-Object{ "'$(Size-Of $_)'" }) -join ', ')" }
function Compare-All($what,[int]$wait=6000){ $null=Wait-Until {@($right.Keys|Where-Object{$null -ne $right[$_] -and (Size-Of $_) -ne [Fx]::KB($right[$_])}).Count -eq 0} $wait
 foreach($k in $right.Keys){ $w=$right[$k]; $g=Size-Of $k; Expect "${what}: $k" ($g -eq $(if($null -eq $w){''}else{[Fx]::KB($w)})) "'$g'$(if($null -eq $w){', none expected'}else{", $w bytes are $([Fx]::KB($w))"})" } }
$PaneWidth=820   # wide enough for the Size column
try{ Note "== sizes, $Part"; $b=New-Object Drawing.Bitmap 320,210; $b.Save("$top\a.png"); $b.Dispose()
 switch($Part){
  'numbers'{
   Put "$top\plain\one.bin" 100000; Put "$top\plain\in\two.bin" 50000; Put "$top\plain\in\in\three.bin" 1; $right['plain']=150001
   Put "$top\hidden\seen.bin" 10000; Put "$top\hidden\.dot.bin" 20000; Put "$top\hidden\h.bin" 40000; Put "$top\hidden\s\sys.bin" 80000; (Get-Item "$top\hidden\h.bin").Attributes='Hidden'; (Get-Item "$top\hidden\s\sys.bin").Attributes='Hidden,System'; (Get-Item "$top\hidden\s").Attributes='Hidden,System,Directory'; $right['hidden']=150000
   $null=New-Item -ItemType Directory "$top\empty","$top\empty in empty\x\y"; $right['empty']=0; $right['empty in empty']=0; Put "$top\nothing in file\0.bin" 0; $right['nothing in file']=0
   Put "$top\compressed\zeros.bin" 3000000; $null=& compact.exe /c /s:"$top\compressed" /q; Note "   compact: $((Get-Item "$top\compressed\zeros.bin").Attributes)"; $right['compressed']=3000000
   Put "$top\compressed for programs\zeros.bin" 3000000; $null=& compact.exe /c /exe:lzx "$top\compressed for programs\zeros.bin"; $right['compressed for programs']=3000000
   Put "$top\hard links\1.bin" 200000; foreach($n in 2,3){ $null=New-Item -ItemType HardLink "$top\hard links\$n.bin" -Target "$top\hard links\1.bin" }; $right['hard links']=600000
   Put "$top\streams\s.bin" 1000; Set-Content -LiteralPath "$top\streams\s.bin" -Stream extra -Value ('x'*500000); $right['streams']=1000
   $p="$top\long"; $null=New-Item -ItemType Directory $p; foreach($i in 1..8){ $p="$p\$('abcdefghi '*5)$i"; [Fx]::Dir($p) }; [IO.File]::WriteAllBytes("\\?\$p\deep.bin",[byte[]]::new(70000)); Note "   the longest path: $("$p\deep.bin".Length) signs"; $right['long']=70000
   Put "$top\trip\big.bin" 900000; [Fx]::Dir("$top\trip."); [IO.File]::WriteAllBytes("\\?\$top\trip.\small.bin",[byte[]]::new(3000)); $right['trip']=900000; $right['trip.']=3000
   Put "$top\over 4 GB\note.bin" 10; $f="$top\over 4 GB\film.bin"; [IO.File]::WriteAllBytes($f,[byte[]]::new(0)); $null=& fsutil.exe sparse setflag "$f"; $s=[IO.File]::Open($f,'Open'); $s.SetLength(5GB); $s.Close(); Note "   sparse: $((Get-Item $f).Attributes)"; $right['over 4 GB']=5GB+10
   Put "$top\one may not be read\ok.bin" 9000; Put "$top\one may not be read\closed\x.bin" 9000; $denied="$top\one may not be read\closed"; $null=& icacls.exe "$denied" /deny "$($env:USERNAME):(RD)"; $right['one may not be read']=$null
   Put "$top\Acme.ClassLibrary\code.cs" 120000; $right['Acme.ClassLibrary']=120000; Put "$top\Solution\Acme.CommonLibrary\code.cs" 60000; Put "$top\Solution\app.cs" 60000; $right['Solution']=120000
   Put "$top\Trip.photoslibrary\p.bin" 120000; $right['Trip.photoslibrary']=120000 }
  'links'{
   Put "$top\real\r.bin" 40000; $right['real']=40000; $null=New-Item -ItemType Junction "$top\real\up" -Target $top; $null=New-Item -ItemType Junction "$top\real\itself" -Target "$top\real"
   Put "$top\far\f.bin" 41000; $right['far']=41000; $null=New-Item -ItemType Junction "$top\far\windows" -Target "$env:WINDIR"
   Put "$top\whole drive\w.bin" 42000; $right['whole drive']=42000; $vol=(& mountvol.exe C: /L).Trim(); $null=& cmd.exe /c mklink /J "$top\whole drive\c" "$vol"; Note "   the drive in a folder: $(Test-Path "$top\whole drive\c\Windows")"
   Put "$top\nowhere\n.bin" 43000; $right['nowhere']=43000; $null=New-Item -ItemType Directory "$top\gone"; $null=New-Item -ItemType Junction "$top\nowhere\gone" -Target "$top\gone"; [IO.Directory]::Delete("$top\gone")
   $null=New-Item -ItemType Junction "$top\link to real" -Target "$top\real"; $null=New-Item -ItemType Junction "$top\link to windows" -Target "$env:WINDIR" }
  'cloud'{ Add-Type -TypeDefinition (Get-Content "$PSScriptRoot\cloud.cs" -Raw); [Cloud]::Make($top); $cloud=$true; Put "$top\here\h.bin" 50000; [Cloud]::Add("$top\here",'online only.bin',700000); [Cloud]::Add("$top\here",'online only.jpg',300000); $right['here']=1050000
   [Cloud]::Add($top,'nobody looked',-1); $right['nobody looked']=$null; [Cloud]::Add($top,'known',-2); [Cloud]::Add("$top\known",'k.bin',810000); $right['known']=810000; Put "$top\mixed\m.bin" 60000; [Cloud]::Add("$top\mixed",'nobody looked',-1); $right['mixed']=$null
   foreach($f in 'here\online only.bin','nobody looked','known','known\k.bin','mixed','mixed\nobody looked'){ Note "      attributes of ${f}: 0x$('{0:X}' -f [int][IO.File]::GetAttributes("$top\$f"))" } }
  'ask'{ Add-Type -TypeDefinition (Get-Content "$PSScriptRoot\cloud.cs" -Raw); [Cloud]::Make($top); $cloud=$true; Put "$top\plain\one.bin" 100000; Put "$top\plain\in\two.bin" 50000; $right['plain']=150000; Put "$top\other\o.bin" 2000000; $right['other']=2000000; $null=New-Item -ItemType Directory "$top\empty"; $right['empty']=0
   Put "$top\partly\ok.bin" 9000; Put "$top\partly\closed\x.bin" 9000; $denied="$top\partly\closed"; $null=& icacls.exe "$denied" /deny "$($env:USERNAME):(RD)"; $right['partly']=$null; Put "$top\Acme.ClassLibrary\code.cs" 120000; [Cloud]::Add($top,'nobody looked',-1); $right['nobody looked']=$null
   Put "$BF\z-$PID\In\Deep\x.png" 0; Copy-Item "$top\a.png" "$BF\z-$PID\In\Deep\x.png" -Force; Copy-Item "$top\a.png" "$BF\z-$PID\In\y.png"; Compress-Archive "$BF\z-$PID\In" "$top\trip.zip" }
  'share'{ Put "$top\plain\one.bin" 100000; $right['plain']=$null }
  'drive'{ if(Test-Path "${Letter}:\"){ throw "$Letter is in use" }; Put "$top\plain\one.bin" 100000; $right['plain']=100000; $null=[Fx]::Many("$top\large",$Files,200,300); $right['large']=[long]$Files*300; $null=& subst.exe "${Letter}:" "$top"; $drive=$true }
 }
 foreach($w in $Without -split ','|Where-Object{$_}){ $right.Remove($w); [IO.Directory]::Move("\\?\$top\$w","$BF\out-$PID-$($w -replace '\W')") }
 $start=if($Part -eq 'drive'){ "${Letter}:\a.png" }elseif($Part -eq 'share'){ '\\localhost\'+($top -replace '^C:','C$')+'\a.png' }else{ "$top\a.png" }; Start-Bf $start $name 2300 1500|ForEach-Object{ Note "   $_" }; if(-not [B]::IsWindowVisible($Pane)){ $null=Cmd 'View>Browse'; Find-Bf }
 $null=Wait-Until {'a.png' -in @(Get-Rows)} 4000; $SizeAt=Size-Column 'a.png'; Note "   the size is in column $SizeAt; $([B]::Send($List,0x1004,0,0)) rows"
 Compare-All 'the list'; Pic $Main "$name-1-list"
 $P.Refresh(); $c0=$P.TotalProcessorTime; Start-Sleep 3; $P.Refresh(); $cpu=($P.TotalProcessorTime-$c0).TotalSeconds; Expect "nothing goes on afterwards" ($cpu -lt 0.3) "$cpu s of processor in 3 s"
 switch($Part){
  'links'{ Expect "links are no rows of their own" (-not @(Get-Rows|Where-Object{$_ -like "link*"})) "$(@(Get-Rows) -join ' | ')" }
  'ask'{ foreach($c in 'plain','plain+other+a.png','empty','partly','Acme.ClassLibrary','nobody looked'){ Ask $c }; $s=@([Cloud]::Said()); Expect 'nothing was fetched, also when asked' ($s.Count -eq 0) "$($s.Count) requests: $($s -join '; ')"
     $x,$y=RowPt ([array]::IndexOf(@(Get-Rows),'trip.zip')); [B]::Dbl($List,$x,$y); $null=Wait-Until { 'In' -in @(Get-Rows) } 4000; Start-Sleep 1; Note "   in the ZIP: In '$(Size-Of 'In')'"; Ask 'In'
     if(Test-Path "$BF\sizes-many\with\big"){ Go "$BF\sizes-many\with"; $null=Wait-Until { 'big' -in @(Get-Rows) } 5000; Ask 'big'; Start-Sleep 3; Pic $Main "$name-big-later"; Ask 'big'; [B]::Click((Ctl 3),10,10); Start-Sleep 5; Pic $Main "$name-big-gone-up"; Note "   after Up while it's calculated: answers $([B]::Alive($Main,2000))" } }
  'share'{ Start-Sleep 3; Expect 'still none by itself' ((Size-Of 'plain') -eq '') "'$(Size-Of 'plain')'"; Ask 'plain'; Expect 'when asked' ((Size-Of 'plain') -eq [Fx]::KB(100000)) "'$(Size-Of 'plain')'" }
  'cloud'{ Start-Sleep 3; $s=@([Cloud]::Said()); Expect 'nothing was fetched' ($s.Count -eq 0) "$($s.Count) requests$(if($s){': '+($s -join '; ')})"; $had=$s.Count
     $q=Start-Process cmd.exe -ArgumentList "/c dir `"$top\nobody looked`"" -PassThru -WindowStyle Hidden; Start-Sleep 2; $s=@([Cloud]::Said()); Note "      to compare, dir in a folder nobody has looked into: $($s.Count-$had) requests: $($s[-1])"; if(-not $q.HasExited){ $q.Kill() } }
  'drive'{ Put "$top\large\part 000\more.bin" 1000; Start-Sleep -Milliseconds 300; $null=& subst.exe "${Letter}:" /d; $drive=$false; Start-Sleep 3; Expect 'the drive taken away: the window answers' ([B]::Alive($Main,2000)) "rows: $(@(Get-Rows|Select-Object -First 6) -join ' | '), title '$([B]::Text($Main))'"; Pic $Main "$name-2-gone" }
 }
}catch{ $bad++; Note "   SCRIPT BROKEN: $($_.Exception.Message) (line $($_.InvocationInfo.ScriptLineNumber))" }finally{ if($P){ Stop-Bf|ForEach-Object{ Note "   $_" } }; if($drive){ $null=& subst.exe "${Letter}:" /d }; if($denied){ $null=& icacls.exe "$denied" /remove:d "$env:USERNAME" }
 # The links go first and by themselves, so that nobody who deletes the folder later can follow one.
 if($cloud){ [Cloud]::Remove() }; if($Part -eq "links"){ foreach($l in @(Get-ChildItem -LiteralPath $top -Directory -Force; Get-ChildItem "$top\real","$top\far","$top\whole drive","$top\nowhere" -Directory -Force)){ if($l.Attributes -band [IO.FileAttributes]::ReparsePoint){ [IO.Directory]::Delete($l.FullName) } } }; Note "$bad wrong" }
