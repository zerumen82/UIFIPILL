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
do {
    $svc = Get-Prop $InstanceId 'DEVPKEY_Device_Service'
    $inf = Get-Prop $InstanceId 'DEVPKEY_Device_DriverInfPath'
    if ($svc -match $VendorService -and $inf -eq $VendorInf) { $restored = $true; break }
    if ($svc -notmatch $VendorService -or $inf -ne $VendorInf) {
        $reboot = $false
        [AicDriverSwitch]::UpdateDriverForPlugAndPlayDevices([IntPtr]::Zero,'USB\VID_A69C&PID_8D83',$VendorInfPath,1,[ref]$reboot) | Out-Null
    }
    Start-Sleep -Seconds 2
} while ((Get-Date) -lt $deadline)

if (-not $restored) {
    & pnputil /add-driver $VendorInfPath /install 2>&1 | ForEach-Object { Log "$_" }
    Start-Sleep -Seconds 5
    $svc = Get-Prop $InstanceId 'DEVPKEY_Device_Service'; $inf = Get-Prop $InstanceId 'DEVPKEY_Device_DriverInfPath'
    if ($svc -match $VendorService -and $inf -eq $VendorInf) { $restored = $true }
}

if ($restored) { Log "OK vendor restored: $(Get-Binding)"; Write-Output "OK: $(Get-Binding)" }
else { Log "CRITICAL: no se pudo restaurar: $(Get-Binding)"; Write-Output "ERROR: no se pudo restaurar: $(Get-Binding)" }