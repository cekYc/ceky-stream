#!/usr/bin/env bash
# UCTAN UCA: gercek NVENC H.264 -> dagitik cok-parent FEC mesh + canli repair -> gecerli video.
# 6 parent ayni H.264 kaynagini (chunk[seq mod N]) sunar; izleyici FEC ile birlestirir,
# p0+p1 oldurulunce FEC maskeler + yedek terfi eder; sonunda H.264'u yeniden kurar.
set -u
cd "$(dirname "$0")" || exit 1

PEER=peer-engine/target/debug/mesh_node.exe
TRACKER=tracker/tracker.exe
B=2048
TMP=$(mktemp -d)
NV="$TMP/src.h264"
RC="$TMP/recovered.h264"

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM mesh_node.exe >/dev/null 2>&1
sleep 0.3

echo ">>> NVENC H.264 kaynak encode (RTX 3060; 320x240, LL, CBR 500k)"
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i testsrc2=size=320x240:rate=30 -t 2 \
  -c:v h264_nvenc -preset p1 -tune ull -bf 0 -rc cbr -b:v 500k -g 60 \
  -f h264 "$NV" || { echo "encode FAIL"; rm -rf "$TMP"; exit 1; }
SIZE=$(wc -c < "$NV")
N=$(( (SIZE + B - 1) / B ))
echo "    kaynak: $SIZE bayt, $N chunk (x$B)"

"$TRACKER" >/dev/null 2>&1 & TPID=$!
sleep 1

declare -a PP
for i in 0 1 2 3 4 5; do
  "$PEER" --role parent --node "p$i" --source "$NV" --block "$B" >"$TMP/p$i.out" 2>&1 & PP[$i]=$!
done
CH=""
for _ in $(seq 1 40); do
  CH=$(grep -m1 '^CHANNEL=' "$TMP/p0.out" 2>/dev/null | cut -d= -f2 | tr -d '\r\n')
  [ -n "$CH" ] && break; sleep 0.3
done
[ -z "$CH" ] && { echo "FAIL: kanal yok"; cat "$TMP/p0.out"; kill $TPID "${PP[@]}" 2>/dev/null; rm -rf "$TMP"; exit 1; }
sleep 2
echo "    kanal ${CH:0:16}..., 6 parent (video kaynagi) hazir"

"$PEER" --role viewer --channel "$CH" --out "$RC" --chunks "$N" --block "$B" >"$TMP/v.out" 2>&1 & VIEWER=$!

sleep 5
echo ">>> p0 (slot 0) olduruluyor"; kill "${PP[0]}" 2>/dev/null; taskkill //F //PID "${PP[0]}" >/dev/null 2>&1
sleep 9
echo ">>> p1 (slot 1) olduruluyor"; kill "${PP[1]}" 2>/dev/null; taskkill //F //PID "${PP[1]}" >/dev/null 2>&1

wait "$VIEWER"; RC_EXIT=$?
echo "--- izleyici ---"; grep -E "aktif parent|dustu|video:|SONUC" "$TMP/v.out" | sed 's/^/    /'

echo ">>> geri kurulan video dogrulamasi"
if cmp -s "$NV" "$RC"; then echo "    cmp: BAYT-TAM esit"; BYTES_OK=1; else echo "    cmp: FARKLI ($(wc -c <"$RC" 2>/dev/null) vs $SIZE)"; BYTES_OK=0; fi
if ffmpeg -v error -i "$RC" -f null - 2>"$TMP/dec.err"; then DEC_OK=1; echo "    decode: hatasiz (tum kareler)"; else DEC_OK=0; echo "    decode HATASI:"; head -2 "$TMP/dec.err" | sed 's/^/      /'; fi
ffprobe -hide_banner -v error -select_streams v:0 -show_entries stream=codec_name,width,height,nb_read_packets -count_packets -of default=noprint_wrappers=1 "$RC" 2>/dev/null | sed 's/^/    /'

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM mesh_node.exe >/dev/null 2>&1
rm -rf "$TMP"
if [ "${RC_EXIT:-1}" -eq 0 ] && [ "$BYTES_OK" -eq 1 ] && [ "$DEC_OK" -eq 1 ]; then
  echo "SONUC: PASS — gercek NVENC video dagitik FEC mesh + 2 repair'den bayt-tam ve cozulebilir gecti."
  exit 0
else echo "SONUC: FAIL"; exit 1; fi
