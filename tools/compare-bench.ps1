# Benches two builds of Rigim in turns (A B B A A B ...), hidden (see run-hidden.ps1), and
# compares their frame times. A laptop drifts by 10% and more as it heats up, so two benches
# run one after the other prove little; taken in turns, the drift hits both builds alike.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\compare-bench.ps1 `
#     -A target\ref\rigim-old.exe -B target\release\rigim.exe `
#     -Song E:\music\song.mp3 -Viz apsu -Rounds 4
#
# -Extra adds options to both (for example "--window 1920x1080"), -ExtraA / -ExtraB to one (to
# compare two settings of the same build, give the same file as -A and -B). One run of A comes
# first and is thrown away: it warms the machine. Nothing else should be running.
param(
    [Parameter(Mandatory = $true)][string]$A,
    [Parameter(Mandatory = $true)][string]$B,
    [Parameter(Mandatory = $true)][string]$Song,
    [string]$Viz = "apsu",
    [int]$Rounds = 4,
    [int]$Seconds = 23,
    [string]$Extra = "",
    [string]$ExtraA = "",
    [string]$ExtraB = "",
    [string]$OutDir = $env:TEMP
)
$tools = $PSScriptRoot
$culture = [Globalization.CultureInfo]::InvariantCulture

# One bench run of a build: its p50, p95 and p99 frame times in milliseconds.
# (PowerShell names ignore case: the build's own options must not be called $extra.)
function Measure-Build([string]$exe, [string]$own, [string]$label) {
    $out = Join-Path $OutDir "compare-$label.txt"
    $command = "`"$exe`" --file `"$Song`" --bench --seconds $Seconds --viz $Viz $Extra $own"
    powershell -NoProfile -ExecutionPolicy Bypass -File "$tools\run-hidden.ps1" `
        -CommandLine $command -Output $out -TimeoutSeconds ($Seconds + 60) | Out-Null
    $line = Get-Content $out | Where-Object { $_ -match 'frame time p50' } | Select-Object -Last 1
    if ($line -notmatch 'p50 ([\d.]+) ms\s+p95 ([\d.]+) ms\s+p99 ([\d.]+) ms') {
        throw "no bench result in $out"
    }
    , @([double]::Parse($Matches[1], $culture), [double]::Parse($Matches[2], $culture),
        [double]::Parse($Matches[3], $culture))
}

function Get-Median([double[]]$values) {
    $sorted = $values | Sort-Object
    $middle = [int][math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 0) { ($sorted[$middle - 1] + $sorted[$middle]) / 2 } else { $sorted[$middle] }
}

Measure-Build $A $ExtraA "warmup" | Out-Null
$runs = @{ A = @(); B = @() }
for ($round = 1; $round -le $Rounds; $round++) {
    # A B, then B A: a steady drift costs each build the same.
    $order = if ($round % 2 -eq 1) { "A", "B" } else { "B", "A" }
    foreach ($build in $order) {
        $exe = if ($build -eq "A") { $A } else { $B }
        $own = if ($build -eq "A") { $ExtraA } else { $ExtraB }
        $run = Measure-Build $exe $own "$build$round"
        $runs[$build] += , $run
        [string]::Format($culture, "round {0} {1}: p50 {2:F2} ms   p95 {3:F2} ms   p99 {4:F2} ms",
            $round, $build, $run[0], $run[1], $run[2])
    }
}
$names = "p50", "p95", "p99"
for ($i = 0; $i -lt 3; $i++) {
    [double]$a = Get-Median ($runs.A | ForEach-Object { $_[$i] })
    [double]$b = Get-Median ($runs.B | ForEach-Object { $_[$i] })
    # Each round's B against its own A: how steady the difference is.
    $ratios = for ($r = 0; $r -lt $Rounds; $r++) { $runs.B[$r][$i] / $runs.A[$r][$i] }
    [double]$low = ($ratios | Measure-Object -Minimum).Minimum
    [double]$high = ($ratios | Measure-Object -Maximum).Maximum
    [string]::Format($culture, "{0}: A {1:F2} ms   B {2:F2} ms   B/A {3:F3} (rounds: {4:F3} to {5:F3})",
        $names[$i], $a, $b, ($b / $a), $low, $high)
}
