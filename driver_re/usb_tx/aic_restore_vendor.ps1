# aic_restore_vendor.ps1 — Restaura el driver vendor aicusbwifi/oem410.inf
# en el AIC8800D80 tras una captura AIC que dejo el dongle en WinUSB.
# NO transmite, NO captura, NO toca el repo. Solo rebindea el device USB.
# Auto-eleva (UAC). Uso: powershell -File aic_restore_vendor.ps1
param(
    [string]$InstanceId = 'USB\VID_A69C&PID_8D83\20220103',
    [string]$VendorService = 'aicusbwifi',
    [string]$VendorInf = 'oem410.inf',
    [string]$LogPath = 'C:\Users\Public\aic_restore_vendor.log'
)

$ErrorActionPreference = 'Stop'
function Log([string]$m) { "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') $m" | Out-File $LogPath -Append -Encoding utf8 }

# ---- re-elevacion UAC ----
$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $argList = @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$PSCommandPath`"")
    foreach ($k in $PSBoundParameters.Keys) { $argList += @("-$k", "`"$($PSBoundParameters[$k])`"") }
    $p = Start-Process powershell -ArgumentList $argList -Verb RunAs -Wait -PassThru
    exit $p.ExitCode
}

$VendorInfPath = Join-Path $env:windir "INF\$VendorInf"
Set-Content $LogPath "=== AIC restore vendor $InstanceId -> $VendorService/$VendorInf ===" -Encoding utf8

# 1.0.109: fast-fail si el AIC no está (la UI lo invoca como sonda cuando
# no ve adaptadores; sin esto esperaría los 45 s del bucle en vano).
# 1.0.110: otra unidad AIC8800 tiene OTRO InstanceId (sufijo distinto):
# resolver por VID&PID antes de declarar ausencia.
if (-not (Get-PnpDevice -InstanceId $InstanceId -ErrorAction SilentlyContinue)) {
    $alt = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_A69C&PID_8D83\*' } |
        Select-Object -First 1
    if ($alt) { Log "InstanceId por defecto no presente; usando detectado: $($alt.InstanceId)"; $InstanceId = $alt.InstanceId }
}
if (-not (Get-PnpDevice -InstanceId $InstanceId -ErrorAction SilentlyContinue)) {
    Log "ERROR: dispositivo AIC no presente ($InstanceId)"
    Write-Output "ERROR: dispositivo AIC no presente"
    exit 1
}

Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class AicDriverSwitch {
  [DllImport("newdev.dll", CharSet=CharSet.Unicode, SetLastError=true)]
  public static extern bool UpdateDriverForPlugAndPlayDevices(IntPtr hwndParent,string hardwareId,string fullInfPath,uint installFlags,out bool rebootRequired);
}
'@

function Get-Prop([string]$id,[string]$key) { (Get-PnpDeviceProperty -InstanceId $id -KeyName $key -ErrorAction SilentlyContinue).Data }
function Get-Binding { "$(Get-Prop $InstanceId 'DEVPKEY_Device_Service') / $(Get-Prop $InstanceId 'DEVPKEY_Device_DriverInfPath')" }

$restored = $false
$deadline = (Get-Date).AddSeconds(45)
$iter = 0; $updLogged = $false
do {
    $svc = Get-Prop $InstanceId 'DEVPKEY_Device_Service'
    $inf = Get-Prop $InstanceId 'DEVPKEY_Device_DriverInfPath'
    if ($svc -match $VendorService -and $inf -eq $VendorInf) { $restored = $true; break }
    # 1.0.109: UpdateDriver cada ~16 s con su retorno registrado una vez.
    if (($iter % 8) -eq 0) {
        $reboot = $false
        $updOk = [AicDriverSwitch]::UpdateDriverForPlugAndPlayDevices([IntPtr]::Zero,'USB\VID_A69C&PID_8D83',$VendorInfPath,1,[ref]$reboot)
        if (-not $updOk -and -not $updLogged) { Log "UpdateDriverForPlugAndPlayDevices sin efecto (retorno=$updOk, reboot=$reboot)"; $updLogged = $true }
    }
    $iter++
    Start-Sleep -Seconds 2
} while ((Get-Date) -lt $deadline)

if (-not $restored) {
    & pnputil /add-driver $VendorInfPath /install 2>&1 | ForEach-Object { Log "$_" }
    # 1.0.109: reiniciar el dispositivo y sondear el binding hasta 30 s
    # (medido 2026-12-11: un solo chequeo a los 5 s era demasiado pronto).
    & pnputil /restart-device $InstanceId 2>&1 | ForEach-Object { Log "$_" }
    $deadline2 = (Get-Date).AddSeconds(30)
    do {
        $svc = Get-Prop $InstanceId 'DEVPKEY_Device_Service'; $inf = Get-Prop $InstanceId 'DEVPKEY_Device_DriverInfPath'
        if ($svc -match $VendorService -and $inf -eq $VendorInf) { $restored = $true; break }
        Start-Sleep -Seconds 2
    } while ((Get-Date) -lt $deadline2)
}

if ($restored) { Log "OK vendor restored: $(Get-Binding)"; Write-Output "OK: $(Get-Binding)" }
else { Log "CRITICAL: no se pudo restaurar: $(Get-Binding)"; Write-Output "ERROR: no se pudo restaurar: $(Get-Binding)" }