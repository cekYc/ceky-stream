#!/usr/bin/env bash
# Dagitik signaling dogrulamasi: tracker + yayinci + izleyici = 3 ayri process.
# Yayinci ve izleyici SDP'yi tracker'in `signal` relay'i uzerinden degisir.
set -u
cd "$(dirname "$0")" || exit 1

TRACKER=tracker/tracker.exe
PEER=peer-engine/target/debug/peer_node.exe

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM peer_node.exe >/dev/null 2>&1
sleep 0.3

BOUT=$(mktemp)
"$TRACKER" >/dev/null 2>&1 & TPID=$!
sleep 1

# yayinci (ayri process) — kanal slug'ini stdout'a yazar
"$PEER" --role broadcaster --blocks 60 >"$BOUT" 2>&1 & BPID=$!

# kanal slug'ini bekle
CH=""
for _ in $(seq 1 40); do
  CH=$(grep -m1 '^CHANNEL=' "$BOUT" 2>/dev/null | cut -d= -f2 | tr -d '\r\n')
  [ -n "$CH" ] && break
  sleep 0.3
done
if [ -z "$CH" ]; then
  echo "FAIL: yayincidan kanal alinamadi"; echo '--- yayinci ---'; cat "$BOUT"
  kill "$TPID" "$BPID" 2>/dev/null; exit 1
fi
echo "kanal: ${CH:0:16}... (uzunluk ${#CH})"

# izleyici (ayri process, foreground) — kanal slug'undan pubkey'i kurar, dogrular
"$PEER" --role viewer --channel "$CH" --blocks 60
RC=$?

echo "--- yayinci ciktisi ---"; cat "$BOUT"
taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM peer_node.exe >/dev/null 2>&1
rm -f "$BOUT"
exit $RC
