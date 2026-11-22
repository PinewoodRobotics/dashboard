#!/bin/bash
# usage: run-in-vm.sh NAME ORACLE_ARGS|none INJECT_ARGS
#   run-in-vm.sh tap "--seconds 4" "tap 600 400"
#   run-in-vm.sh list none "--list-monitors"
# Runs touch-inject (and optionally touch-oracle) in the Windows VM's desktop session, where
# injection is allowed, then copies the logs to $LOG_DIR. Expects the repo synced and built there:
#   vm.sh sync ~/.t3/projects/dashboard
#   vm.sh ssh 'cd C:\work\dashboard\apps\comp-gpui; cargo build --release -p touch-inject'
set -euo pipefail
VM=${VM:-/Volumes/T9/vms/win11-arm/vm.sh}
GUEST_APP=${GUEST_APP:-'C:\work\dashboard\apps\comp-gpui'}
LOG_DIR=${LOG_DIR:-$(cd "$(dirname "$0")/../.." && pwd)/target/touch-inject-logs}
GUEST_LOGS='C:\work\touch-inject\logs'
[[ $# -eq 3 ]] || { sed -n '2,8p' "$0" >&2; exit 2; }
name=$1

printf '%s\n%s\n%s\n' "$1" "$2" "$3" | "$VM" ssh '
  $logs = "'"$GUEST_LOGS"'"
  New-Item -Force -ItemType Directory $logs | Out-Null
  Set-Content -Encoding ascii "$logs\job.txt" ([Console]::In.ReadToEnd().TrimEnd())
  Remove-Item -ErrorAction SilentlyContinue "$logs\'"$name"'.*"
  $ps1 = "'"$GUEST_APP"'\tools\touch-inject\run.ps1"
  $bin = "'"$GUEST_APP"'\target\release"
  $a = New-ScheduledTaskAction -Execute powershell.exe `
    -Argument "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File $ps1 -Bin $bin -Logs $logs"
  $p = New-ScheduledTaskPrincipal -UserId dev -LogonType Interactive -RunLevel Limited
  Register-ScheduledTask -TaskName touch-inject -Action $a -Principal $p -Force | Out-Null
  Start-ScheduledTask -TaskName touch-inject'

for _ in $(seq 1 120); do
  sleep 1
  "$VM" ssh "Select-String -Quiet '^done' $GUEST_LOGS\\$name.inject.log" 2>/dev/null | grep -q True && break
done
mkdir -p "$LOG_DIR"
"$VM" ssh "Get-Content $GUEST_LOGS\\$name.inject.log" > "$LOG_DIR/$name.inject.log"
"$VM" ssh "if (Test-Path $GUEST_LOGS\\$name.oracle.log) { Get-Content $GUEST_LOGS\\$name.oracle.log }" \
  > "$LOG_DIR/$name.oracle.log"
cat "$LOG_DIR/$name.inject.log"
echo "logs: $LOG_DIR/$name.*.log"
