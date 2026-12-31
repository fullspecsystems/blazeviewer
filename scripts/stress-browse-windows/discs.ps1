# Makes the files for karaoke.ps1 in the folder -In: a karaoke song as two files, as a ZIP and as a raw rip, and disc images, whole, cut off and wrong.
#   -Cdg a .cdg file (such as demo/copilot.cdg of the public repo blaze-cdg)
param([Parameter(Mandatory)][string]$In,[Parameter(Mandatory)][string]$Cdg,[int]$Seconds=368)
$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Drawing,System.IO.Compression,System.IO.Compression.FileSystem
if(Test-Path $In){ throw "$In is there already" }; foreach($d in 'files','zip','bin','iso','parts','photos'){ $null=New-Item -ItemType Directory "$In\$d" }
# A silent MP3: frames of 128 kbit/s and 44.1 kHz with nothing in them.
$n=[int]($Seconds*44100/1152); $mp3=New-Object byte[] ($n*417); for($i=0;$i -lt $n;$i++){ $a=$i*417; $mp3[$a]=0xFF; $mp3[$a+1]=0xFB; $mp3[$a+2]=0x90; $mp3[$a+3]=0x64 }
[IO.File]::WriteAllBytes("$In\files\Copilot.mp3",$mp3); Copy-Item $Cdg "$In\files\Copilot.cdg"
function Photo($to,$text,$r,$g,$b){ $p=New-Object Drawing.Bitmap 640,420; $c=[Drawing.Graphics]::FromImage($p); $c.Clear([Drawing.Color]::FromArgb($r,$g,$b)); $f=New-Object Drawing.Font 'Segoe UI',44; $c.DrawString($text,$f,[Drawing.Brushes]::White,20,150); $c.Dispose(); $p.Save($to); $p.Dispose() }
Photo "$In\photos\p1.png" 'photo one' 40 90 160; Photo "$In\photos\p2.png" 'photo two' 150 60 40
function Pack($zip,[string[]]$files){ $z=[IO.Compression.ZipFile]::Open($zip,'Create'); foreach($f in $files){ $null=[IO.Compression.ZipFileExtensions]::CreateEntryFromFile($z,$f,(Split-Path $f -Leaf)) }; $z.Dispose() }
Pack "$In\zip\Copilot.zip" "$In\files\Copilot.mp3","$In\files\Copilot.cdg"; Pack "$In\zip\Holiday.zip" "$In\photos\p1.png","$In\photos\p2.png"; Copy-Item "$In\photos\p1.png" "$In\zip\a.png"
# A raw rip: 2,352 bytes of sound and 96 of graphics, 75 times a second.
$g=[IO.File]::ReadAllBytes($Cdg); $s=[int][Math]::Floor($g.Length/96); $raw=New-Object byte[] ($s*2448); for($i=0;$i -lt $s;$i++){ [Array]::Copy($g,$i*96,$raw,$i*2448+2352,96) }; [IO.File]::WriteAllBytes("$In\bin\Copilot.bin",$raw)
$x=New-Object byte[] (2448*2000); (New-Object Random 7).NextBytes($x); [IO.File]::WriteAllBytes("$In\bin\random-fits.bin",$x); [IO.File]::WriteAllBytes("$In\bin\random.bin",$x[0..99999]); [IO.File]::WriteAllBytes("$In\bin\empty.bin",@()); Copy-Item "$In\photos\p1.png" "$In\bin\a.png"
# Disc images by Windows' own maker. Kinds: 1 only the short names, 3 with Joliet's long ones, 4 UDF.
$long='Sehr lange Bildnamen mit Umlauten äöüß und Leerzeichen'; $null=New-Item -ItemType Directory "$In\parts\disc\Straße und Größe\tief","$In\parts\disc\Zweiter Ordner"; Photo "$In\parts\disc\$long 1.png" 'on the disc 1' 30 120 70; Photo "$In\parts\disc\Straße und Größe\Über den Wölken.png" 'on the disc 2' 120 30 90; Photo "$In\parts\disc\Straße und Größe\tief\日本 é.png" 'on the disc 3' 90 90 20; Photo "$In\parts\disc\Zweiter Ordner\$long 2.png" 'on the disc 4' 20 90 120
Add-Type 'using System;using System.IO;using System.Runtime.InteropServices.ComTypes;public static class Disc{public static void Write(object s,string to){var i=(IStream)s;using(var f=File.Create(to)){var b=new byte[65536];var n=System.Runtime.InteropServices.Marshal.AllocHGlobal(4);while(true){i.Read(b,b.Length,n);int k=System.Runtime.InteropServices.Marshal.ReadInt32(n);if(k==0)break;f.Write(b,0,k);}}}}'
foreach($k in @(3,'long'),@(1,'short'),@(4,'udf')){ $m=New-Object -ComObject IMAPI2FS.MsftFileSystemImage; $m.FileSystemsToCreate=$k[0]; $m.VolumeName='TESTDISC'; try{ $m.Root.AddTree("$In\parts\disc",$false); [Disc]::Write($m.CreateResultImage().ImageStream,"$In\iso\$($k[1]).iso"); "$($k[1]).iso $((Get-Item "$In\iso\$($k[1]).iso").Length)" }catch{ "$($k[1]).iso not made: $($_.Exception.Message)" } }
Photo "$In\iso\a.png" 'beside' 80 80 80; $w=[IO.File]::ReadAllBytes("$In\iso\long.iso")
[IO.File]::WriteAllBytes("$In\iso\cut-half.iso",$w[0..([int]($w.Length/2))]); [IO.File]::WriteAllBytes("$In\iso\cut-listing.iso",$w[0..(2048*19)]); [IO.File]::WriteAllBytes("$In\iso\empty.iso",@()); [IO.File]::WriteAllBytes("$In\iso\noise.iso",$x[0..399999])
# The same disc as a .bin with raw sectors: 16 bytes before each 2,048, and 288 after.
$n=[int]($w.Length/2048); $rb=New-Object byte[] ($n*2352); for($i=0;$i -lt $n;$i++){ $a=$i*2352; for($j=1;$j -le 10;$j++){ $rb[$a+$j]=255 }; $q=$i+150; $min=[Math]::Floor($q/4500); $sec=[Math]::Floor($q/75)%60; $fr=$q%75; $rb[$a+12]=[Convert]::ToByte("$min",16); $rb[$a+13]=[Convert]::ToByte("$sec",16); $rb[$a+14]=[Convert]::ToByte("$fr",16); $rb[$a+15]=1; [Array]::Copy($w,$i*2048,$rb,$a+16,2048) }; [IO.File]::WriteAllBytes("$In\iso\disc-raw.bin",$rb)
Get-ChildItem $In -Recurse -File|ForEach-Object{ "$($_.FullName.Substring($In.Length+1)) $($_.Length)" }
