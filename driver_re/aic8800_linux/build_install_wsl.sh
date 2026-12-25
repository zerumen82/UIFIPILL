#!/bin/sh
# Reaplica y recompila aic8800_fdrv con MON_XMIT + guard RX (cont.300-301).
# Ejecutar dentro de WSL (distro uifipill-wps) donde exista /root/aic8800-build y /opt/wsl-kernel-build/linux.
set -eu
PATCH_DIR="$(cd "$(dirname "$0")" && pwd)"
SRC=/root/aic8800-build
KDIR=/opt/wsl-kernel-build/linux
MOD=/lib/modules/$(uname -r)/kernel/drivers/net/wireless/aic8800/aic8800_fdrv.ko
if [ ! -d "$SRC/drivers/aic8800/aic8800_fdrv" ]; then echo "no existe $SRC/drivers/aic8800/aic8800_fdrv"; exit 1; fi
if [ ! -d "$KDIR" ]; then echo "no existe $KDIR"; exit 1; fi
cd "$SRC"
if git apply --check "$PATCH_DIR/0001-monitor-xmit-carrier-rx-guard.patch" 2>/dev/null; then
  git apply "$PATCH_DIR/0001-monitor-xmit-carrier-rx-guard.patch"
  echo "patch aplicado"
else
  echo "patch ya aplicado o no aplica limpio (continuo con build)"
fi
make -C "$KDIR" M="$SRC/drivers/aic8800" CONFIG_RWNX_MON_XMIT=y modules -j4
echo "build ok"
if [ -f "$MOD" ]; then cp -p "$MOD" "$MOD.bak"; fi
cp "$SRC/drivers/aic8800/aic8800_fdrv/aic8800_fdrv.ko" "$MOD"
sync
echo "instalado en $MOD"
echo "recarga manual (solo si el AIC no está en uso): modprobe -r aic8800_fdrv aic_load_fw && modprobe aic_load_fw && modprobe aic8800_fdrv"