# capture_vendor_tx.ps1 - Captura USBPcap del TX REAL del driver vendor
# (netr28ux) para replicar el formato exacto del URB en nuestra implementacion.
# Fuerza TX con: restart-device (re-init) + perfil con clave falsa + connect
# (auth/assoc al aire) + scans en bucle. Auto-eleva (UAC). Solo redes propias/autorizadas.
# Salida: vendor_tx.pcap  (parsear con parse_usb_out.py)
$ErrorActionPreference = 'Continue'
$LOG  = 'D:\PROJECTS\UIFIPILL\driver_re\wdk\capture_vendor_tx.log'
$PCAP = 'D:\PROJECTS\UIFIPILL\driver_re\wdk\vendor_tx.pcap'
$USBP = "$env:ProgramFiles\USBPcap\USBPcapCmd.exe"
$CTRL = '\\.\USBPcap1'
$HWID = 'USB\VID_148F&PID_3070\1.0'
function Log([string]$m) {
    $line = "[{0}] {1}" -f (Get-Date -Format 'HH:mm:ss'), $m
    Add-Content -LiteralPath $LOG -Value $line -Encoding UTF8
    Write-Output $line
}
$id = [Security.Principal.WindowsIdentity]::GetCurrent()
$pr = New-Object Security.Principal.WindowsPrincipal($id)
if (-not $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Log "no-admin: relanzando elevado (UAC)"
    $hostExe = (Get-Process -Id $PID).Path
    Start-Process -FilePath $hostExe -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$PSCommandPath) -Verb RunAs | Out-Null
    exit
}
Set-Content -LiteralPath $LOG "=== capture_vendor_tx $(Get-Date) ==="

# 1) Asegurar driver vendor
$svc = (Get-PnpDeviceProperty -InstanceId $HWID -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
Log "servicio actual: $svc"
if ("$svc" -ne 'netr28ux') {
    Log "restaurando netr28ux (restore_run3)..."
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File 'D:\PROJECTS\UIFIPILL\driver_re\usb_tx\restore_run3.ps1' | Out-Null
    Start-Sleep -Seconds 8
    $svc = (Get-PnpDeviceProperty -InstanceId $HWID -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
    Log "servicio tras restore: $svc"
}
$iface = (netsh wlan show interfaces 2>&1 | Out-String)
$ifName = $null
$lines = $iface -split "`n"
for ($i = 0; $i -lt $lines.Count; $i++) {
    if ($lines[$i] -match '802\.11n USB Wireless LAN Card') {
        for ($j = $i; $j -ge 0; $j--) {
            if ($lines[$j] -match '^\s*Nombre\s*:\s*(.+)$') { $ifName = $Matches[1].Trim(); break }
        }
    }
}
Log "interfaz vendor: '$ifName'"
if (-not $ifName) { Log "X no encuentro la interfaz del RT3070"; exit 1 }

# 2) Captura
if (Test-Path -LiteralPath $PCAP) { Remove-Item -LiteralPath $PCAP -Force }
Log "USBPcap -> $PCAP"
$cap = Start-Process -FilePath $USBP -ArgumentList @('-d', $CTRL, '-A', '-o', $PCAP) -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 3
if ($cap.HasExited) { Log "X USBPcapCmd salio exit=$($cap.ExitCode)"; exit 1 }
Log "captura viva pid=$($cap.Id)"

# 3) Forzar TX
Log "restart-device (re-init vendor)"
pnputil /restart-device $HWID 2>&1 | Out-Null
Start-Sleep -Seconds 8

$xml = @'
<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
  <name>UFPLPROBE</name>
  <SSIDConfig><SSID><name>La Fory 3H</name></SSID></SSIDConfig>
  <connectionType>ESS</connectionType>
  <connectionMode>manual</connectionMode>
  <MSM><security><authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>dummy12345</keyMaterial></sharedKey></security></MSM>
</WLANProfile>
'@
$xmlPath = "$env:TEMP\ufplprobe.xml"
Set-Content -LiteralPath $xmlPath -Value $xml -Encoding ASCII
$add = netsh wlan add profile filename="$xmlPath" interface="$ifName" 2>&1 | Out-String
Log ("add profile: " + ($add.Trim() -replace '\s+', ' '))
for ($k = 1; $k -le 4; $k++) {
    $c = netsh wlan connect name=UFPLPROBE ssid="La Fory 3H" interface="$ifName" 2>&1 | Out-String
    Log ("connect $k : " + ($c.Trim() -replace '\s+', ' '))
    Start-Sleep -Seconds 3
    $s = netsh wlan show interfaces 2>&1 | Out-String
    Log ("  estado: " + (($s -split "`n" | Where-Object { $_ -match 'Estado\s*:' }) -join ' ').Trim())
}
for ($k = 1; $k -le 5; $k++) { $null = netsh wlan show networks interface="$ifName" 2>&1; Start-Sleep -Seconds 1 }
netsh wlan delete profile name=UFPLPROBE interface="$ifName" 2>&1 | Out-Null

# 4) Parar
Start-Sleep -Seconds 2
if (-not $cap.HasExited) { $cap.Kill() }
Wait-Process -Id $cap.Id -ErrorAction SilentlyContinue
if (Test-Path -LiteralPath $PCAP) { Log "OK pcap $((Get-Item $PCAP).Length) bytes" } else { Log "X sin pcap" }
Log "=== FIN ==="
