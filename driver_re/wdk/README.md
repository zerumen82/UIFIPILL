# rt3070raw.sys — experimento WDM

Driver kernel WDM para `USB\VID_148F&PID_3070` que sustituye a WinUSB por
URBs enviados directamente al hub. Objetivo: ejecutar **el mismo código de
protocolo** de `driver_re/usb_tx` sobre una pila USB distinta, para medir si el
hecho de que `TXDONE` diga éxito pero no aparezcan frames deauth en el aire
depende del transporte usermode (libusb/WinUSB) o de los bytes que el chip
realmente transmite.

## Estado

- `rt3070raw.c` compila y enlaza con MSVC 14.29 + headers/libs KM del
  paquete NuGet `Microsoft.Windows.WDK.x64 10.0.26100.6584` (el instalador
  standalone del WDK 28000 falló: exige VS 2026; el WDK NuGet no trae libs
  KMDF, por eso es WDM puro, no KMDF).
- Firma de test con `driver_re/labtest.pfx` (`testsigning` requerido).
- Herramientas de `usb_tx` recompiladas contra el driver sin tocar una línea
  de protocolo: `rusb_shim` implementa la API rusb 0.9 sobre IOCTLs.

## IOCTLs

| IOCTL | Petición | Respuesta |
|---|---|---|
| `IOCTL_RT_VENDOR` | `RT_VENDOR_REQ` (bmRequestType, bRequest, wValue, wIndex, wLength, timeout, datos) | datos del control IN |
| `IOCTL_RT_BULK_OUT` | `RT_BULK_REQ` (endpoint, longitud, timeout, datos) | bytes enviados |
| `IOCTL_RT_BULK_IN` | `RT_BULK_REQ` | datos leídos del EP 0x81 |
| `IOCTL_RT_GET_INFO` | — | `RT_INFO` (VID/PID, pipes listos) |

Interfaz de dispositivo: `{6B4A9F20-7C13-4E2B-9C4E-1D5F83A6B001}`.

## Build

```powershell
& driver_re\wdk\rt3070raw\build.ps1                       # .sys
# catálogo + firma:
& '...\bin\10.0.26100.0\x86\Inf2Cat.exe' /driver:<dir> /os:10_x64
& signtool sign /f labtest.pfx /p uifipill-lab /fd sha256 rt3070raw.sys
& signtool sign /f labtest.pfx /p uifipill-lab /fd sha256 rt3070raw.cat
cd driver_re\wdk\wdk_tx && cargo build --release           # tools sobre IOCTL
```

## Instalación / reversión

```powershell
& driver_re\wdk\rt3070raw\install_rt3070raw.ps1   # auto-elevado
& driver_re\wdk\rt3070raw\restore_winusb.ps1      # vuelve a WinUSB
```

Nota: el `DriverVer` del INF debe ser **más reciente** que el de
`rt3070_winusb.inf` (10/01/2026) o SetupAPI marca nuestro paquete como
"Superado" y no lo instala. Inf2Cat rechaza fechas en el futuro **en UTC**
(no en hora local).

## Veredicto

Pendiente de medir. Criterio: captura con la RT73 en monitor en el canal del
objetivo mientras se emite deauth desde la RT3070 con estas herramientas.
`TXDONE` por sí solo **no** cuenta como éxito; hace falta ver la trama
subtipo 12 en el pcap.
