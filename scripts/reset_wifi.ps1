param(
  [string]$AdapterName = ''
)

# E0-26: reset elevado del adaptador WiFi cuando restore_managed por OID no
# despierta el stack de scan de Windows. Log SIEMPRE en ruta absoluta.
$log = Join-Path $env:TEMP 'uifipill_wifi_reset.log'
function Write-Log($m) { Add-Content -Path $log -Value ("{0} {1}" -f (Get-Date -Format o), $m) }

Write-Log "=== reset WiFi start (adapter='$AdapterName') ==="
try {
  # El frontend puede pasar un nombre desactualizado (p. ej. "Wi-Fi" cuando
  # el adaptador real es "Wi-Fi 3"). Si no existe, buscar el candidato real.
  if ($AdapterName -and -not (Get-NetAdapter -Name $AdapterName -ErrorAction SilentlyContinue)) {
    Write-Log "adaptador '$AdapterName' no existe; buscando candidato Ralink/RT73"
    $AdapterName = ''
  }
  if (-not $AdapterName) {
    $candidate = Get-NetAdapter -ErrorAction Stop | Where-Object {
      $_.InterfaceDescription -match 'RT73|Ralink|802\.11n|Wireless LAN' -and $_.Status -ne 'Disabled'
    } | Select-Object -First 1
    if ($candidate) { $AdapterName = $candidate.Name }
  }
  if (-not $AdapterName) { throw 'No se encontró adaptador WiFi candidato' }
  Write-Log "adapter=$AdapterName"
  Disable-NetAdapter -Name $AdapterName -Confirm:$false -ErrorAction Stop
  Write-Log 'disabled'
  Start-Sleep -Seconds 3
  Enable-NetAdapter -Name $AdapterName -Confirm:$false -ErrorAction Stop
  Write-Log 'enabled'
  Start-Sleep -Seconds 6
  $a = Get-NetAdapter -Name $AdapterName -ErrorAction SilentlyContinue
  Write-Log ("status=" + $a.Status)
  $s = netsh wlan show networks 2>&1 | Out-String
  $line = ($s -split "`r?`n" | Where-Object { $_ -match 'redes visibles' } | Select-Object -First 1)
  Write-Log ("scan=" + $line)
  Write-Log '=== done ==='
} catch {
  Write-Log ("ERR=" + $_.Exception.Message)
}
