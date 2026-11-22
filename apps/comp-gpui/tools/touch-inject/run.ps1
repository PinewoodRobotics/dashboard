# Runs one touch-inject job in the interactive desktop session (started by run-in-vm.sh through a
# scheduled task). Job file lines: name, touch-oracle args or "none", touch-inject args.
param([string]$Bin, [string]$Logs = 'C:\work\touch-inject\logs')
$ErrorActionPreference = 'Continue'
$job = Get-Content "$Logs\job.txt"
$name = $job[0]; $oracleArgs = $job[1]; $injectArgs = $job[2]
$out = "$Logs\$name.inject.log"
"session=$((Get-Process -Id $PID).SessionId) user=$env:USERNAME" | Set-Content $out
$oracle = $null
if ($oracleArgs -ne 'none') {
  $oracle = Start-Process -PassThru "$Bin\touch-oracle.exe" `
    -ArgumentList (@("$Logs\$name.oracle.log") + ($oracleArgs -split ' ' | Where-Object { $_ }))
  Start-Sleep -Milliseconds 1500
}
$p = Start-Process -PassThru -Wait -NoNewWindow "$Bin\touch-inject.exe" -ArgumentList $injectArgs `
  -RedirectStandardOutput "$out.stdout" -RedirectStandardError "$out.stderr"
Get-Content "$out.stdout", "$out.stderr" | Add-Content $out
Remove-Item "$out.stdout", "$out.stderr"
"exit=$($p.ExitCode)" | Add-Content $out
if ($oracle) { $oracle.WaitForExit() }
"done" | Add-Content $out
