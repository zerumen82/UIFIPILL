# aic_soft_reset.ps1 - Ciclo disable/enable del AIC8800D80 (intento de recuperación por software).
# NO transmite, NO captura. Útil cuando el probe AIC en WSL queda en -110 (MM_SET_STACK_START_REQ)
# y se quiere evitar un power-cycle físico. Puede NO bastar (solo el power-cycle/rebind físico está
# confirmado como recuperación). Auto-eleva (UAC).
param(
    [string]$InstanceId = 'USB\VID_A69C&PID_8D83\20220103',
    [string]$LogPath = 'C:\Users\Public\aic_soft_reset.log'
)

$ErrorActionPreference = 'Continue'
function Log([string]$m) { "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss') $m" | Out-File $LogPath -Append -Encoding utf8 }

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    $argList = @('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$PSCommandPath`"")
    foreach ($k in $PSBoundParameters.Keys) { $argList += @("-$k", "`"$($PSBoundParameters[$k])`"") }
    $p = Start-Process powershell -ArgumentList $argList -Verb RunAs -Wait -PassThru
    exit $p.ExitCode
}

Set-Content $LogPath "=== AIC soft reset $InstanceId ===" -Encoding utf8

if (-not (Get-PnpDevice -InstanceId $InstanceId -ErrorAction SilentlyContinue)) {
    $alt = Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like 'USB\VID_A69C&PID_8D83\*' } |
        Select-Object -First 1
    if ($alt) { Log "InstanceId por defecto no presente; usando detectado: $($alt.InstanceId)"; $InstanceId = $alt.InstanceId }
}
$dev = Get-PnpDevice -InstanceId $InstanceId -ErrorAction SilentlyContinue
if (-not $dev) {
    Log "ERROR: dispositivo AIC no presente ($InstanceId)"
    Write-Output "ERROR: dispositivo AIC no presente"
    exit 1
}
Log "antes: status=$($dev.Status) class=$($dev.Class) problem=$($dev.Problem) friendly=$($dev.FriendlyName)"

# Disable/Enable es más fuerte que restart-device. Puede romper un attach usbipd activo.
$dis = Disable-PnpDevice -InstanceId $InstanceId -Confirm:$false -ErrorAction SilentlyContinue 2>&1 | Out-String
Log "disable: $($dis.Trim()) rc=$LASTEXITCODE"
Start-Sleep -Seconds 2
$en = Enable-PnpDevice -InstanceId $InstanceId -Confirm:$false -ErrorAction SilentlyContinue 2>&1 | Out-String
Log "enable: $($en.Trim()) rc=$LASTEXITCODE"
Start-Sleep -Seconds 3

$dev2 = Get-PnpDevice -InstanceId $InstanceId -ErrorAction SilentlyContinue
$status = if ($dev2) { $dev2.Status } else { 'NOT_FOUND' }
$problem = if ($dev2) { $dev2.Problem } else { '' }
Log "despues: status=$status problem=$problem"

if ($status -eq 'OK') {
    Log "OK: ciclo disable/enable completado (status=OK). Si el AIC seguía en -110 dentro de WSL, vuelve a adjuntar y prueba; si persiste, solo power-cycle/replug está confirmado."
    Write-Output "OK: AIC disable/enable completado (status=OK, problem=$problem). Intento de recuperación hecho; si el -110 persiste en WSL, hace falta power-cycle/replug."
    exit 0
}
Log "ERROR: dispositivo no quedó OK: status=$status problem=$problem"
Write-Output "ERROR: AIC no quedó OK tras disable/enable (status=$status problem=$problem)"
exit 2
