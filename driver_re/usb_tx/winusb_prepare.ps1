# winusb_prepare.ps1 — Prepara el RT3070 para TX raw (netr28ux -> WinUSB).
# NO toca la alimentacion ni hace kick FIRMWARE(8): solo cambia el binding de
# driver. Reversible: restore_netr28ux.ps1. Solo redes propias/autorizadas.
# Se auto-eleva (UAC). Log con ruta absoluta fija (regla 5 del proyecto).
$log = 'C:\Users\Public\uifipill_winusb_prepare.log'
function L($m) {
    try { Add-Content -LiteralPath $log -Value ("{0}  {1}" -f (Get-Date -Format 'HH:mm:ss'), $m) -Encoding UTF8 } catch {}
}

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    L 'elevating...'
    Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$PSCommandPath) -Verb RunAs
    exit 0
}

Set-Content -LiteralPath $log -Value '=== winusb_prepare: netr28ux -> WinUSB ===' -Encoding UTF8

$dir  = $PSScriptRoot
$inst = 'USB\VID_148F&PID_3070\1.0'
$hwid = 'USB\VID_148F&PID_3070'

# 1.0.110: otra unidad RT3070 (otro puerto) tiene otro sufijo de instancia:
# resolver por VID&PID si el exacto \1.0 no está presente.
if (-not (Get-PnpDevice -InstanceId $inst -PresentOnly -ErrorAction SilentlyContinue)) {
    $alt3070 = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_148F&PID_3070\*' } |
        Select-Object -First 1
    if ($alt3070) { L "inst por defecto no presente; usando detectado: $($alt3070.InstanceId)"; $inst = $alt3070.InstanceId }
}

# Localiza el INF: recursos planos junto al exe, layout del repo o workspace dev.
$infCands = @(
    (Join-Path $dir 'rt3070_winusb.inf'),
    (Join-Path $dir '..\driver_re\usb_tx\rt3070_winusb.inf'),
    (Join-Path $dir '..\..\driver_re\usb_tx\rt3070_winusb.inf'),
    'D:\PROJECTS\UIFIPILL\driver_re\usb_tx\rt3070_winusb.inf'
)
$inf = $infCands | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $inf) { L 'ERROR: rt3070_winusb.inf no encontrado'; Write-Output 'WINUSB_FAIL no-inf'; exit 1 }
$inf = (Resolve-Path -LiteralPath $inf).Path
$cat = [IO.Path]::ChangeExtension($inf, '.cat')
L "inf=$inf"
L "cat=$cat existe=$(Test-Path -LiteralPath $cat) firma=$((Get-AuthenticodeSignature $cat).Status)"

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class UiFiDrv {
    [DllImport("newdev.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern bool DiInstallDriverW(IntPtr hwndParent, string InfPath, uint Flags, out bool NeedReboot);
    [DllImport("newdev.dll", SetLastError=true, CharSet=CharSet.Unicode)]
    public static extern bool UpdateDriverForPlugAndPlayDevices(IntPtr hwndParent, string HardwareId, string FullInfPath, uint InstallFlags, out bool bRebootRequired);
}
"@

function Svc { (Get-PnpDeviceProperty -InstanceId $inst -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data }

$svc = Svc
L "service inicial=$svc"
if ($svc -match 'WinUSB') {
    L 'YA en WinUSB: no se toca nada'
    Write-Output 'WINUSB_OK already'
    exit 0
}

L '0. limpiar paquetes WinUSB previos (INF viejo/incompleto en el store)'
$enum = pnputil /enum-drivers 2>&1 | Out-String
$blocks = $enum -split '(?=Nombre publicado)'
if ($blocks.Count -le 1) { $blocks = $enum -split '(?=Published Name)' }
foreach ($b in $blocks) {
    if ($b -match 'rt3070_winusb\.inf' -and $b -match '(oem\d+\.inf)') {
        $o = $Matches[1]
        L "   borrando $o (rt3070_winusb.inf previo)"
        pnputil /delete-driver $o /uninstall /force 2>&1 | ForEach-Object { L "      $_" }
    }
}
Start-Sleep -Seconds 2

L '1. publicar INF+cat'
pnputil /add-driver "$inf" /install 2>&1 | ForEach-Object { L "   $_" }
Start-Sleep -Seconds 4
L "   service tras add=$(Svc)"

L '2. DiInstallDriverW'
$rb = $false
$ok = [UiFiDrv]::DiInstallDriverW([IntPtr]::Zero, $inf, 0, [ref]$rb)
L "   ok=$ok reboot=$rb err=$([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
Start-Sleep -Seconds 6

$svc = Svc
if ($svc -notmatch 'WinUSB') {
    L '3. UpdateDriverForPlugAndPlayDevices FORCE'
    $rb = $false
    $ok = [UiFiDrv]::UpdateDriverForPlugAndPlayDevices([IntPtr]::Zero, $hwid, $inf, 1, [ref]$rb)
    L "   ok=$ok reboot=$rb err=$([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
    Start-Sleep -Seconds 6
    $svc = Svc
}

if ($svc -notmatch 'WinUSB') {
    L '4. remove-device + rescan'
    pnputil /remove-device $inst 2>&1 | ForEach-Object { L "   $_" }
    Start-Sleep -Seconds 3
    pnputil /scan-devices 2>&1 | ForEach-Object { L "   $_" }
    Start-Sleep -Seconds 8
    $svc = Svc
}

if ($svc -notmatch 'WinUSB') {
    $rb = $false
    $ok = [UiFiDrv]::DiInstallDriverW([IntPtr]::Zero, $inf, 0, [ref]$rb)
    L "5. DiInstall retry ok=$ok err=$([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
    Start-Sleep -Seconds 8
    $svc = Svc
}

$dev = Get-PnpDevice -InstanceId $inst -ErrorAction SilentlyContinue
L "FINAL service=$svc status=$($dev.Status) problem=$($dev.Problem)"
if ($svc -match 'WinUSB') {
    Write-Output 'WINUSB_OK service=WinUSB'
    exit 0
} else {
    Write-Output ('WINUSB_FAIL service=' + $svc)
    exit 2
}
