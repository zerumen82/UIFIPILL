# Verificación post-reinicio: comprueba que rt3070raw.sys cargó y responde IOCTL.
# Se programa como tarea ONSTART con SYSTEM; escribe en fichero para poder
# leer la evidencia aunque la sesión interactiva se haya interrumpido.
$log = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\wdk_verify.log'
$tools = 'D:\PROJECTS\UIFIPILL\driver_re\wdk\wdk_tx\target\release'
Set-Content $log "=== verify WDK $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') ==="
Start-Sleep 20
"device: $((Get-PnpDevice -InstanceId 'USB\VID_148F&PID_3070\1.0' -ErrorAction SilentlyContinue).Status)" | Out-File $log -Append
"service: $((Get-Service rt3070raw -ErrorAction SilentlyContinue).Status)" | Out-File $log -Append
"link: $(Test-Path '\\.\rt3070raw')" | Out-File $log -Append
& "$tools\rt3070_probe.exe" *>&1 | Out-File $log -Append
"probe exit=$LASTEXITCODE" | Out-File $log -Append
'FIN' | Out-File $log -Append
