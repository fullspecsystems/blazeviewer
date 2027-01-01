# The photo on screen and some of its neighbours are moved away by another program: what do the title, the count and the arrow keys do then?
#   -Gone: which of 1.png to 8.png go; 1.png is on screen      -Back: they come back after that
param([string]$Gone='1,2,4',[string]$Keys='39,39,39,37,37,37',[switch]$Back)
. "$PSScriptRoot\common.ps1"; $name="gonenext-$PID"; $c="$BF\c-$name"; $null=New-Item -ItemType Directory "$c\here","$c\there"; $o=@("== gone-next $Gone")
$b=New-Object Drawing.Bitmap 1200,800; 1..8|ForEach-Object{ $g=[Drawing.Graphics]::FromImage($b); $g.Clear([Drawing.Color]::FromArgb(22*$_,200-18*$_,90)); $g.Dispose(); $b.Save("$c\here\$_.png") }; $b.Dispose()
function Says($w){ $script:o+="   ${w}: '$([B]::Text($Main))', $(@(Get-Rows).Count) rows" }
try{ Start-Bf "$c\here\1.png" $name 1500 900|ForEach-Object{ $o+=$_ }; $null=Wait-Until {@(Get-Rows).Count -eq 8} 5000; Start-Sleep 1; Says 'at the start'
 foreach($n in $Gone.Split(',')){ Move-Item "$c\here\$n.png" "$c\there" }; foreach($ms in 300,700,1500,2500){ Start-Sleep -Milliseconds $ms; Says "$Gone moved away, +$ms ms" }; Pic $Main "$name-1"
 foreach($k in $Keys.Split(',')){ [B]::Key($Main,[int]$k); foreach($ms in 120,500){ Start-Sleep -Milliseconds $ms; Says "key $k, +$ms ms" } }; Pic $Main "$name-2"
 if($Back){ foreach($n in $Gone.Split(',')){ Move-Item "$c\there\$n.png" "$c\here" }; Start-Sleep 2; Says 'back again'; foreach($k in $Keys.Split(',')){ [B]::Key($Main,[int]$k); Start-Sleep -Milliseconds 500; Says "key $k" } }
}catch{ $o+="STOPPED: $($_.Exception.Message)" }finally{ if($P){ Stop-Bf|ForEach-Object{ $o+=$_ } } }; $o; "pictures: $name-*"
