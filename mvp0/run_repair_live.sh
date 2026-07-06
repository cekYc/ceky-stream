#!/usr/bin/env bash
# CANLI mesh repair: tracker + parent1 + parent2 + izleyici = ayri process'ler.
# Izleyici parent1'e baglanir; parent1 process'i oldurulur; izleyici WebRTC baglanti
# durumundan dususu algilar, tracker'dan yedegi (parent2) alir, terfi eder, yayina devam.
set -u
cd "$(dirname "$0")" || exit 1

PEER=peer-engine/target/debug/peer_node.exe
TRACKER=tracker/tracker.exe

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM peer_node.exe >/dev/null 2>&1
sleep 0.3

P1=$(mktemp); P2=$(mktemp); V=$(mktemp)

"$TRACKER" >/dev/null 2>&1 & TPID=$!
sleep 1

# parent1 (base 0) — izleyici ONA baglanacak (tek aday)
"$PEER" --role broadcaster --blocks 100000 --base 0 >"$P1" 2>&1 & PARENT1=$!

# kanal slug'ini bekle
CH=""
for _ in $(seq 1 40); do
  CH=$(grep -m1 '^CHANNEL=' "$P1" 2>/dev/null | cut -d= -f2 | tr -d '\r\n')
  [ -n "$CH" ] && break
  sleep 0.3
done
[ -z "$CH" ] && { echo "FAIL: kanal alinamadi"; cat "$P1"; kill $TPID $PARENT1 2>/dev/null; exit 1; }
echo "kanal: ${CH:0:16}..."

# izleyici — parent1'e baglanir (repair modu: PASS ancak repair sonrasi yeni blokla)
"$PEER" --role viewer --channel "$CH" --mode repair >"$V" 2>&1 & VIEWER=$!
sleep 3   # parent1'den blok kurtar

# parent2 (base 1000000) — yedek; ayni kanali sunar, distinct node id
"$PEER" --role broadcaster --blocks 100000 --base 1000000 >"$P2" 2>&1 & PARENT2=$!
sleep 1.5

echo ">>> parent1 olduruluyor (churn)"
kill "$PARENT1" 2>/dev/null
taskkill //F //PID "$PARENT1" >/dev/null 2>&1

# izleyicinin bitmesini bekle (PASS -> exit 0, timeout -> exit 1)
wait "$VIEWER"; RC=$?

echo "--- izleyici ciktisi ---"; cat "$V"
taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM peer_node.exe >/dev/null 2>&1
rm -f "$P1" "$P2" "$V"
echo "izleyici exit: $RC"
exit $RC
