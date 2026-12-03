# Revierte RT3070 a WinUSB (transporte original de driver_re/usb_tx).
# Solo redes propias/autorizadas. Auto-elevado; log directo a fichero.
$ErrorActionPreference = 'Continue'
$log = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\rt3070raw_restore.log'
function W { param($m) "$((Get-Date -Format 'HH:mm:ss')) $m" | Out-File -FilePath $log -Append -Encoding utf8 }

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  $a = @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$PSCommandPath`"")
  Start-Process powershell.exe -ArgumentList $a -Verb RunAs | Out-Null
  exit 0
}
Set-Content $log "=== restore WinUSB $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') ==="
$id = 'USB\VID_148F&PID_3070\1.0'
$winusb = 'D:\PROJECTS\UIFIPILL\driver_re\usb_tx\rt3070_winusb.inf'
$r = & pnputil /add-driver $winusb /install 2>&1
W "add winusb: $($r -join ' | ')"
Start-Sleep 2
$r = & pnputil /enum-devices /instanceid $id /drivers 2>&1
W "bindings: $(($r | Select-String 'oem\d+\.inf' | ForEach-Object { $_.Line.Trim() }) -join ' / ')"
$d = Get-PnpDevice -InstanceId $id -ErrorAction SilentlyContinue
W "device: status=$($d.Status) problem=$($d.Problem)"
W 'DONE'
