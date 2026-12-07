$ErrorActionPreference = 'Stop'

$log = 'C:\Users\Public\aic_safe_rebind_test.log'
$usbInf = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\aic_winusb_pkg2\aic8800_winusb.inf'
$usbCat = [System.IO.Path]::ChangeExtension($usbInf, '.cat')
$vendorFwInf = "$env:windir\INF\oem406.inf"
$vendorWifiInf = "$env:windir\INF\oem410.inf"
$exe = 'D:\PROJECTS\UIFIPILL\driver_re\usb_tx\target\release\aic_fw.exe'
$instance = 'USB\VID_A69C&PID_8D83\20220103'

function Log([string]$message) {
    "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff') $message" |
        Out-File -FilePath $log -Append -Encoding utf8
}

function Get-AicDevice {
    Get-PnpDevice -PresentOnly |
        Where-Object { $_.InstanceId -match '^USB\\VID_A69C&PID_8D(80|83)\\' } |
        Select-Object -First 1
}

function Get-DeviceProperty([string]$instanceId, [string]$key) {
    (Get-PnpDeviceProperty -InstanceId $instanceId -KeyName $key -ErrorAction SilentlyContinue).Data
}

function Get-Binding($device) {
    if (-not $device) { return 'absent' }
    $service = Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service'
    $inf = Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_DriverInfPath'
    "$($device.InstanceId) service=$service inf=$inf"
}

$switchSource = @'
using System;
using System.Runtime.InteropServices;
public static class AicDriverSwitch {
    [DllImport("newdev.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern bool UpdateDriverForPlugAndPlayDevices(
        IntPtr hwndParent,
        string hardwareId,
        string fullInfPath,
        uint installFlags,
        out bool rebootRequired);
}
'@

$principal = New-Object Security.Principal.WindowsPrincipal(
    [Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $elevatedArgs = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    $process = Start-Process -FilePath "$env:windir\System32\WindowsPowerShell\v1.0\powershell.exe" `
        -ArgumentList $elevatedArgs -Verb RunAs -Wait -PassThru
    exit $process.ExitCode
}

Set-Content -Path $log -Value "=== AIC reversible WinUSB IPC/RX test ===" -Encoding utf8
$switchAttempted = $false
$resultCode = 0
$scanJob = $null
$originalNoHalt = $env:AIC_NOHALT

try {
    foreach ($path in @($usbInf, $usbCat, $vendorFwInf, $vendorWifiInf, $exe)) {
        if (-not (Test-Path $path)) { throw "Required rollback/test file missing: $path" }
    }

    $device = Get-AicDevice
    if (-not $device -or $device.InstanceId -ne $instance) {
        throw "Expected AIC 8D83 instance not present; found $(Get-Binding $device)"
    }
    $currentService = Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service'
    $currentInf = Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_DriverInfPath'
    if ($currentService -notmatch 'aicusbwifi' -or $currentInf -ne 'oem410.inf') {
        throw "Known-good vendor binding changed; refusing rebind: $(Get-Binding $device)"
    }

    Log "Initial binding: $(Get-Binding $device)"
    Log 'Staging signed WinUSB package without /install; vendor packages are not removed.'
    $stage = & pnputil /add-driver $usbInf 2>&1
    $stage | ForEach-Object { Log "$_" }
    if ($LASTEXITCODE -ne 0) { throw "WinUSB package staging failed ($LASTEXITCODE)" }

    Log 'Starting the RT3070-style hot-rebind with the AIC radio actively scanning.'
    $scanJob = Start-Job -ScriptBlock {
        while ($true) {
            & netsh.exe wlan show networks mode=bssid 'interface=Wi-Fi 6' | Out-Null
            Start-Sleep -Milliseconds 250
        }
    }
    Start-Sleep -Seconds 3
    if ($scanJob.State -ne 'Running') { throw "AIC managed scan job stopped: $($scanJob.State)" }

    Add-Type -TypeDefinition $switchSource
    $switchAttempted = $true
    $reboot = $false
    $ok = [AicDriverSwitch]::UpdateDriverForPlugAndPlayDevices(
        [IntPtr]::Zero, 'USB\VID_A69C&PID_8D83', $usbInf, 1, [ref]$reboot)
    if (-not $ok) {
        $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
        throw "WinUSB rebind failed: Win32 $errorCode"
    }
    if ($reboot) { throw 'Windows requested reboot; stopping without rebooting.' }

    $deadline = (Get-Date).AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 500
        $device = Get-AicDevice
        $binding = Get-Binding $device
        Log "Post-rebind: $binding"
        if ($device -and $device.InstanceId -match 'PID_8D83' -and
            (Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service') -match 'WinUSB') {
            break
        }
    } while ((Get-Date) -lt $deadline)
    if (-not $device -or $device.InstanceId -notmatch 'PID_8D83' -or
        (Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service') -notmatch 'WinUSB') {
        throw "WinUSB did not bind to running PID 8D83: $(Get-Binding $device)"
    }
    Stop-Job -Id $scanJob.Id
    Remove-Job -Id $scanJob.Id
    $scanJob = $null

    $env:AIC_NOHALT = '1'
    Log 'AIC_NOHALT=1: leaving the firmware endpoint halt state untouched.'
    Log 'Reading descriptors.'
    $desc = & $exe desc 2>&1
    $desc | ForEach-Object { Log "$_" }
    if (($desc -join "`n") -notmatch 'ep addr=0x02' -or
        ($desc -join "`n") -notmatch 'ep addr=0x81') {
        throw 'Expected runtime endpoints EP2 OUT / EP81 IN were not found.'
    }

    Log 'Running read-only IPC probe.'
    $probe = & $exe 2>&1
    $probe | ForEach-Object { Log "$_" }
    if (($probe -join "`n") -match '\[OK\] id=') {
        $frequencies = @(2412, 2437, 5180)
        $frequencyArg = $frequencies -join ','
        $durationSeconds = 12
        $pcapPath = 'C:\Users\Public\aic_mon_test.pcap'
        Log "CFM received; starting one passive monitor session on $frequencyArg MHz for ${durationSeconds}s/channel (pcap=$pcapPath)."
        $monitor = & $exe monmulti $frequencyArg $durationSeconds $pcapPath 2>&1
        $monitorText = $monitor -join "`n"
        $monitor | ForEach-Object {
            if ("$_" -match '^(MM_|ME_|monitor: total=|monitor: channel |monitor: multi:|BSSIDs seen|cannot create monitor vif)') {
                Log "$_"
            }
        }
        if ($LASTEXITCODE -ne 0) { throw "Monitor multi-channel test failed (exit $LASTEXITCODE)" }
        $cfmCount = [regex]::Matches($monitorText, 'ME_MONITOR: \[OK\] id=5138').Count
        if ($cfmCount -ne $frequencies.Count) {
            throw "Expected $($frequencies.Count) monitor CFMs, got $cfmCount."
        }
        $channelSummaries = [regex]::Matches($monitorText, 'monitor: channel (\d+) MHz frames=(\d+)')
        if ($channelSummaries.Count -ne $frequencies.Count) {
            throw "Expected $($frequencies.Count) per-channel RX summaries, got $($channelSummaries.Count)."
        }
        foreach ($summary in $channelSummaries) {
            if ([int]$summary.Groups[2].Value -le 0) {
                throw "No RX frames verified at $($summary.Groups[1].Value) MHz."
            }
        }
    } else {
        throw 'Read-only IPC probe produced no CFM; monitor test cannot proceed.'
    }
}
catch {
    $resultCode = 1
    Log "TEST ERROR: $_"
}
finally {
    if ($null -eq $originalNoHalt) {
        Remove-Item Env:AIC_NOHALT -ErrorAction SilentlyContinue
    } else {
        $env:AIC_NOHALT = $originalNoHalt
    }
    if ($scanJob) {
        Stop-Job -Id $scanJob.Id -ErrorAction SilentlyContinue
        Remove-Job -Id $scanJob.Id -ErrorAction SilentlyContinue
    }
    if ($switchAttempted) {
        Log 'Restoring the installed vendor driver; no driver packages will be deleted.'
        $restoreDeadline = (Get-Date).AddSeconds(45)
        $restored = $false
        $lastRestoreTarget = ''
        $lastRestoreAttempt = [datetime]::MinValue
        do {
            $device = Get-AicDevice
            if ($device) {
                if ($device.InstanceId -match 'PID_8D80') {
                    $hardwareId = 'USB\VID_A69C&PID_8D80'
                    $vendorInf = $vendorFwInf
                    $expectedService = 'aicloadfw'
                    $expectedInf = 'oem406.inf'
                } else {
                    $hardwareId = 'USB\VID_A69C&PID_8D83'
                    $vendorInf = $vendorWifiInf
                    $expectedService = 'aicusbwifi'
                    $expectedInf = 'oem410.inf'
                }

                $service = Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service'
                $inf = Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_DriverInfPath'
                if ($device.InstanceId -match 'PID_8D83' -and
                    $service -match 'aicusbwifi' -and $inf -eq 'oem410.inf') {
                    Log "Vendor binding restored: $(Get-Binding $device)"
                    $restored = $true
                    break
                }

                if (($service -notmatch $expectedService -or $inf -ne $expectedInf) -and
                    ($hardwareId -ne $lastRestoreTarget -or
                     ((Get-Date) - $lastRestoreAttempt).TotalSeconds -ge 10)) {
                    $lastRestoreTarget = $hardwareId
                    $lastRestoreAttempt = Get-Date
                    $reboot = $false
                    $ok = [AicDriverSwitch]::UpdateDriverForPlugAndPlayDevices(
                        [IntPtr]::Zero, $hardwareId, $vendorInf, 1, [ref]$reboot)
                    if ($ok -and -not $reboot) {
                        Log "Vendor rebind requested for $hardwareId."
                    } else {
                        $errorCode = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
                        Log "Vendor API rebind result ok=$ok reboot=$reboot Win32=$errorCode; trying pnputil install."
                        $restore = & pnputil /add-driver $vendorInf /install 2>&1
                        $restore | ForEach-Object { Log "$_" }
                    }
                }
            }
            Start-Sleep -Seconds 2
        } while ((Get-Date) -lt $restoreDeadline)

        if (-not $restored) {
            $device = Get-AicDevice
            $service = if ($device) { Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_Service' } else { '' }
            $inf = if ($device) { Get-DeviceProperty $device.InstanceId 'DEVPKEY_Device_DriverInfPath' } else { '' }
            if ($device -and $device.InstanceId -match 'PID_8D83' -and
                $service -match 'aicusbwifi' -and $inf -eq 'oem410.inf') {
                Log "Vendor binding restored: $(Get-Binding $device)"
                $restored = $true
            }
        }
        if (-not $restored) {
            $resultCode = 2
            Log "CRITICAL: vendor rollback not verified: $(Get-Binding (Get-AicDevice))"
        }
    }
    Log "=== TEST END result=$resultCode ==="
}

exit $resultCode
