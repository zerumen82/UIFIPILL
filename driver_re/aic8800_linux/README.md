# aic8800_fdrv (Linux/WSL) - parche monitor TX para reaver (cont.300-301)

## Problema
- `CONFIG_RWNX_MON_XMIT` estaba desactivado en el build instalado y `rwnx_open()`
  dejaba `netif_carrier_off` incondicional en monitor: el qdisc descartaba todo
  TX antes de `ndo_start_xmit` (reaver/aireplay no emitían auth/assoc; beacon RX sí).
- Con MON_XMIT activo, un frame RX marcado MONITOR|FORWARD y `CONFIG_RWNX_MON_DATA=n`
  provocaba NULL ptr en `rwnx_rxdataind_aicwf` (`skb_monitor` NULL).

## Fix
- `rwnx_main.c`: carrier ON en monitor cuando `CONFIG_RWNX_MON_XMIT` está definido;
  `netif_carrier_off` solo para no-monitor.
- `rwnx_rx.c`: si `!CONFIG_RWNX_MON_DATA`, limpiar `RX_STAT_FORWARD` en la rama
  monitor (tratar como solo-monitor).

## Build (dentro de WSL uifipill-wps, fuente /root/aic8800-build)
```sh
make -C /opt/wsl-kernel-build/linux M=/root/aic8800-build/drivers/aic8800 CONFIG_RWNX_MON_XMIT=y modules -j4
cp drivers/aic8800/aic8800_fdrv/aic8800_fdrv.ko /lib/modules/$(uname -r)/kernel/drivers/net/wireless/aic8800/aic8800_fdrv.ko
sync
# recargar (sin ciclos destructivos si el AIC está sano): modprobe -r aic8800_fdrv aic_load_fw && modprobe aic_load_fw && modprobe aic8800_fdrv
```

## Evidencia (2026-12-25)
- Antes: carrier=0, 0 líneas `monitor_if_xmit`, reaver sin asociación (Receive timeout).
- Después (AIC limpio, sin -110): carrier=1, reaver asoció a La Fory 3H 2,4
  `D8:A7:56:31:BF:13` ch1 (`Associated with ...`), intercambio EAPOL, WSC NACK 0x02
  del AP. Sin oops (parche RX). Ver memory cont.300-301.

## Nota
Parche mínimo; no cambia el repo git del driver (solo esta copia). Reaplicar sobre
la fuente AIC8800 usada en `/root/aic8800-build`.
