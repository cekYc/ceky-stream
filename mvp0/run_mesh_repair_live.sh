#!/usr/bin/env bash
# COK-PARENT FEC + CANLI REPAIR birlesik, dagitik.
# tracker + 6 parent (p0..p5: 4 aktif slot + 2 yedek) + izleyici. Izleyici k=4 parent'tan
# FEC ile ceker; p0 ve p1 process'leri sirayla oldurulur; FEC dususu maskeler (0 donma) VE
# izleyici tracker havuzundan yedek (p4, p5) terfi eder. Sureklilik ~%100 kalmali.
set -u
cd "$(dirname "$0")" || exit 1

PEER=peer-engine/target/debug/mesh_node.exe
TRACKER=tracker/tracker.exe
TMP=$(mktemp -d)

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM mesh_node.exe >/dev/null 2>&1
sleep 0.3

"$TRACKER" >/dev/null 2>&1 & TPID=$!
sleep 1

declare -a PP
for i in 0 1 2 3 4 5; do
  "$PEER" --role parent --node "p$i" >"$TMP/p$i.out" 2>&1 & PP[$i]=$!
done

# kanal slug'ini (p0'dan) bekle
CH=""
for _ in $(seq 1 40); do
  CH=$(grep -m1 '^CHANNEL=' "$TMP/p0.out" 2>/dev/null | cut -d= -f2 | tr -d '\r\n')
  [ -n "$CH" ] && break
  sleep 0.3
done
[ -z "$CH" ] && { echo "FAIL: kanal alinamadi"; cat "$TMP/p0.out"; kill $TPID "${PP[@]}" 2>/dev/null; exit 1; }
sleep 2   # tum parent'lar kaydolsun (izleyici 6 aday gorsun)
echo "kanal: ${CH:0:16}..., 6 parent hazir"

"$PEER" --role viewer --channel "$CH" >"$TMP/v.out" 2>&1 & VIEWER=$!

sleep 5
echo ">>> p0 (slot 0) olduruluyor"
kill "${PP[0]}" 2>/dev/null; taskkill //F //PID "${PP[0]}" >/dev/null 2>&1

sleep 9
echo ">>> p1 (slot 1) olduruluyor"
kill "${PP[1]}" 2>/dev/null; taskkill //F //PID "${PP[1]}" >/dev/null 2>&1

wait "$VIEWER"; RC=$?
echo "--- izleyici ciktisi ---"; cat "$TMP/v.out"

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM mesh_node.exe >/dev/null 2>&1
rm -rf "$TMP"
echo "izleyici exit: $RC"
exit $RC
