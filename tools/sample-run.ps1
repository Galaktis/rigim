# Runs Rigim hidden (see run-hidden.ps1) with the given arguments and prints, every few seconds,
# its CPU time, the cores it used since the last sample, its memory and its thread count: for
# checking a busy loop or a leak without looking at the screen.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\sample-run.ps1 `
#     -RigimArgs "--file song.mp3 --mute --cycle 2 --seconds 150" -Label cycle -Seconds 150 -Every 15
#
# Rigim's own output goes to <Label>.txt in -OutDir (default: the system temp folder).
# Only one Rigim may run at a time: the sampler looks the process up by name.
param(
    [Parameter(Mandatory = $true)][string]$RigimArgs,
    [Parameter(Mandatory = $true)][string]$Label,
    [int]$Seconds = 30,
    [int]$Every = 5,
    [string]$Exe = "",
    [string]$OutDir = $env:TEMP
)
$tools = $PSScriptRoot
# (Windows PowerShell 5.1 has no $PSScriptRoot yet while binding parameter defaults.)
if (-not $Exe) { $Exe = Join-Path (Split-Path -Parent $tools) "target\release\rigim.exe" }
$job = Start-Job -ScriptBlock {
    param($tools, $exe, $a, $out, $timeout)
    powershell -NoProfile -ExecutionPolicy Bypass -File "$tools\run-hidden.ps1" `
        -CommandLine "`"$exe`" $a" -Output $out -TimeoutSeconds $timeout
} -ArgumentList $tools, $Exe, $RigimArgs, (Join-Path $OutDir "$Label.txt"), ($Seconds + 30)
$start = Get-Date
$previous = $null
while (((Get-Date) - $start).TotalSeconds -lt ($Seconds + 20)) {
    Start-Sleep -Seconds $Every
    $p = Get-Process -Name rigim -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $p) { if ($previous) { break } else { continue } }
    $cpu = $p.TotalProcessorTime.TotalSeconds
    $t = ((Get-Date) - $start).TotalSeconds
    $rate = if ($previous) { ($cpu - $previous[0]) / ($t - $previous[1]) } else { 0 }
    "{0,-10} t={1,5:N1}s  cpu={2,6:N1}s  cores used since last sample={3,5:N2}  private={4,6:N0} MB  working set={5,6:N0} MB  threads={6}" -f `
        $Label, $t, $cpu, $rate, ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB), $p.Threads.Count
    $previous = @($cpu, $t)
}
Wait-Job $job -Timeout 60 | Out-Null
Receive-Job $job
Remove-Job $job -Force
