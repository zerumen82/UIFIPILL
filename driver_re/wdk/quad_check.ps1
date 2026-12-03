# quad_check.ps1 - Verificacion cruzada con 4 radios (solo redes propias/autorizadas).
# Sujeto TX: RT3070 (WinUSB crudo). Receptores independientes:
#   R1 RT73      (Wi-Fi 7)  -> monitor ch<N> con Npcap  (pasada 1)
#   R2 AIC8800   (Wi-Fi 6)  -> escaneo managed          (pasada 2)
#   R3 RTL8188FTV(Wi-Fi 5)  -> escaneo managed          (pasada 2)
# Emite beacons con SSID unico y comprueba si ALGUN receptor los ve.
# Requiere: firmware cargado + radio inicializada (rt3070_init OK) antes.
param(
  [string]$Ssid = 'QUADPROBE1',
  [int]$Chan = 1,
  [int]$TxCount = 4000,
  [int]$ScanRounds = 6
)
$ErrorActionPreference = 'Continue'
$wdk   = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk'
$root  = 'D:\PROJECTS\UIFIPILL\driver_re\usb_tx'
$tools = "$root\target\release"
$capPs1 = 'D:\PROJECTS\UIFIPILL\driver_re\wdk\rt3070raw\wdk_capture.ps1'
New-Item -ItemType Directory -Force -Path $wdk | Out-Null
$logFile = "$wdk\quad_check.log"
Set-Content $logFile "=== quad_check ssid=$Ssid ch=$Chan $(Get-Date) ==="
function W($m) { $line = "{0}  {1}" -f (Get-Date -Format 'HH:mm:ss'), $m; $line; Add-Content $logFile $line }

# ---------- 0. estado del sujeto ----------
$dev = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.InstanceId -eq 'USB\VID_148F&PID_3070\1.0' }
W "0) RT3070 presente=$([bool]$dev) status=$($dev.Status)"

# ---------- 1. pasada monitor (RT73 ch<N>) ----------
$monPcap = "$wdk\quad_mon.pcap"
$monLog  = "$wdk\quad_mon.log"
Remove-Item $monPcap, $monLog -ErrorAction SilentlyContinue
W "1) RT73 monitor ch$Chan -> lanzando captura (UAC) ..."
Start-Process powershell.exe -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$capPs1`"",'-Secs','32','-Out',"`"$monPcap`"",'-Log',"`"$monLog`"") -Verb RunAs | Out-Null
Start-Sleep 9
W "   TX $Ssid ($TxCount frames, formato new)"
Push-Location $root
& "$tools\rt3070_beacon_probe.exe" $Ssid $Chan $TxCount new 2>&1 | Select-Object -Last 2 | ForEach-Object { W "   $_" }
Pop-Location
Start-Sleep 26
W "   captura monitor: $((Get-Content $monLog -ErrorAction SilentlyContinue | Select-Object -Last 2) -join ' | ')"

# ---------- 2. pasada managed (AIC8800 + RTL8188FTV) ----------
W "2) escaneos managed simultaneos mientras TX"
$txLog = "$wdk\quad_tx.log"
$tx = Start-Process -FilePath "$tools\rt3070_beacon_probe.exe" -ArgumentList @($Ssid,$Chan,$TxCount,'new') -PassThru -WindowStyle Hidden -RedirectStandardOutput $txLog -RedirectStandardError "$txLog.err"
W "   tx pid=$($tx.Id)"
$ifs = @('Wi-Fi 6','Wi-Fi 5','Wi-Fi 7')
$hits = 0
for ($r = 1; $r -le $ScanRounds; $r++) {
  foreach ($i in $ifs) {
    $out = netsh wlan show networks interface="$i" 2>&1
    $n = ($out | Select-String -Pattern '^SSID \d+ :').Count
    $hit = ($out | Select-String -Pattern "SSID \d+ : $([regex]::Escape($Ssid))").Count
    if ($hit -gt 0) { $hits += $hit }
    W ("   r{0} {1}: redes={2} hit_{3}={4}" -f $r, $i, $n, $Ssid, $hit)
  }
}
if (-not $tx.HasExited) { Stop-Process -Id $tx.Id -Force }
$txRes = (Get-Content $txLog -ErrorAction SilentlyContinue | Select-Object -Last 1)
W "   TX final: $txRes"

# ---------- 3. veredicto ----------
W "3) VEREDICTO"
$monSeen = 0
if (Test-Path $monPcap) {
  $py = @"
import struct,sys
p=r'$monPcap'
n=0
try:
    f=open(p,'rb'); f.read(24)
    while True:
        h=f.read(16)
        if len(h)<16: break
        _,_,cap,_=struct.unpack('<IIII',h); d=f.read(cap)
        if len(d)<cap: break
        rt=struct.unpack('<H',d[2:4])[0]; b=d[rt:]
        if len(b)<40: continue
        fc=struct.unpack('<H',b[:2])[0]
        if ((fc>>2)&3)==0 and ((fc>>4)&15)==8 and b[10:16].hex(':')=='de:ad:be:ef:13:37': n+=1
except Exception as e:
    pass
print(n)
"@
  $monSeen = [int](& python -c $py 2>$null | Select-Object -Last 1)
}
W "   beacons propios en monitor RT73 : $monSeen"
W "   apariciones del SSID en managed : $hits"
if ($monSeen -gt 0 -or $hits -gt 0) {
  W "   => TX CONFIRMADA AL AIRE (receptor independiente la vio)"
} else {
  W "   => ningun receptor la vio (monitor+managed). TX no verificada."
}
