$shell = Get-Process rpiforge-shell -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $shell) { Write-Output "shell not running"; exit }
$ids = New-Object System.Collections.Generic.HashSet[int]
$queue = New-Object System.Collections.Generic.Queue[int]
$queue.Enqueue($shell.Id)
[void]$ids.Add($shell.Id)
while ($queue.Count -gt 0) {
  $current = $queue.Dequeue()
  $kids = Get-CimInstance Win32_Process -Filter "ParentProcessId=$current" -ErrorAction SilentlyContinue
  foreach ($kid in $kids) {
    if ($ids.Add([int]$kid.ProcessId)) { $queue.Enqueue([int]$kid.ProcessId) }
  }
}
$procs = $ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
$total = ($procs | Measure-Object -Property WorkingSet64 -Sum).Sum
Write-Output ("tree RSS = " + [math]::Round($total / 1MB) + " MB, processes = " + $procs.Count)
$procs | Group-Object ProcessName | ForEach-Object {
  $sum = ($_.Group | Measure-Object -Property WorkingSet64 -Sum).Sum
  Write-Output ("  " + $_.Name + ": " + [math]::Round($sum / 1MB) + " MB x" + $_.Count)
}
