# Instala rt3070raw.sys (WDM) en USB\VID_148F&PID_3070, sustituyendo WinUSB.
# Solo redes propias/autorizadas. Auto-elevado; log directo a fichero (Start-Transcript no fiable).
$ErrorActionPreference = 'Continue'
$log = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\rt3070raw_install.log'
$dir = 'D:\PROJECTS\UIFIPILL\driver_re\wdk\rt3070raw'
function W { param($m) "$((Get-Date -Format 'HH:mm:ss')) $m" | Out-File -FilePath $log -Append -Encoding utf8 }

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  $a = @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$PSCommandPath`"")
  Start-Process powershell.exe -ArgumentList $a -Verb RunAs | Out-Null
  exit 0
}

Set-Content $log "=== install rt3070raw $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') ==="
# certificado de test confiado (testsigning)
Import-Certificate -FilePath 'D:\PROJECTS\UIFIPILL\driver_re\labtest.cer' -CertStoreLocation 'Cert:\LocalMachine\TrustedPublisher' -ErrorAction SilentlyContinue | Out-Null
Import-Certificate -FilePath 'D:\PROJECTS\UIFIPILL\driver_re\labtest.cer' -CertStoreLocation 'Cert:\LocalMachine\Root' -ErrorAction SilentlyContinue | Out-Null
W 'cert importado'
foreach($f in @('rt3070raw.sys','rt3070raw.cat','rt3070raw.inf')){
  if (-not (Test-Path "$dir\$f")) { W "FALTA $f"; exit 2 }
}
W "firmas: $((Get-AuthenticodeSignature "$dir\rt3070raw.sys").Status)"

# 1) localizar el device node de la RT3070
$dev = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'USB\VID_148F&PID_3070*' } | Select-Object -First 1
if (-not $dev) { W 'RT3070 no presente'; exit 3 }
W "device: $($dev.InstanceId) status=$($dev.Status)"

# 2) quitar el driver actual (WinUSB) y empujar el nuestro
$out = & pnputil /add-driver "$dir\rt3070raw.inf" /install 2>&1
W "pnputil add: $($out -join ' | ')"
$oem = ($out | Select-String -Pattern 'oem\d+\.inf' | ForEach-Object { $_.Matches.Value } | Select-Object -First 1)
if ($oem) {
  $upd = & pnputil /update-device $dev.InstanceId "$dir\rt3070raw.inf" /force 2>&1
  W "pnputil update: $($upd -join ' | ')"
} else {
  $upd = & pnputil /update-device $dev.InstanceId "$dir\rt3070raw.inf" /force 2>&1
  W "pnputil update (sin oem): $($upd -join ' | ')"
}

Start-Sleep 2
$dev2 = Get-PnpDevice -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -like 'USB\VID_148F&PID_3070*' } | Select-Object -First 1
W "device despues: status=$($dev2.Status) problem=$($dev2.Problem)"
$svc = Get-Service rt3070raw -ErrorAction SilentlyContinue
W "servicio rt3070raw: $($svc.Status)"
W "interface: $((Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Control\DeviceClasses' -ErrorAction SilentlyContinue | Where-Object { $_.Name -match '6b4a9f20' }).Name)"
W 'DONE'
