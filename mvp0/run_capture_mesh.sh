#!/usr/bin/env bash
# CANLI EKRAN -> DAGITIK source->relay->izleyici FEC mesh -> gecerli video.
# source: gdigrab ekran -> NVENC -> FEC+imza -> TUM relay'lere yayar (tek gercek block_seq).
# relay: source'tan full blok alir, izleyiciye atanan SLOT'un shard'ini forward eder.
# izleyici: 4 relay'den FEC ile birlestirir, canli H.264'u yeniden kurar.
set -u
cd "$(dirname "$0")" || exit 1

PEER=peer-engine/target/debug/mesh_node.exe
TRACKER=tracker/tracker.exe
B=4096
TMP=$(mktemp -d)
RAW="$TMP/raw.h264"
OUT="$TMP/out.h264"

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM mesh_node.exe >/dev/null 2>&1
taskkill //F //IM ffmpeg.exe    >/dev/null 2>&1
sleep 0.3

"$TRACKER" >/dev/null 2>&1 & TPID=$!
sleep 1

echo ">>> source: gdigrab EKRAN -> NVENC -> canli pipe -> source (4 relay bekler)"
( ffmpeg -hide_banner -loglevel error -f gdigrab -framerate 30 -i desktop -t 3 \
    -vf "scale=1280:720,format=yuv420p" \
    -c:v h264_nvenc -preset p1 -tune ull -bf 0 -rc cbr -b:v 8M -g 60 -f h264 - \
  | "$PEER" --role source --node src --relays 4 --block "$B" --raw "$RAW" ) >"$TMP/src.out" 2>&1 & SRCPID=$!

CH=""
for _ in $(seq 1 40); do
  CH=$(grep -m1 '^CHANNEL=' "$TMP/src.out" 2>/dev/null | cut -d= -f2 | tr -d '\r\n')
  [ -n "$CH" ] && break; sleep 0.3
done
[ -z "$CH" ] && { echo "FAIL: kanal yok"; cat "$TMP/src.out"; kill $TPID $SRCPID 2>/dev/null; rm -rf "$TMP"; exit 1; }
echo "    kanal ${CH:0:16}..."

echo ">>> 4 relay baglaniyor (source'tan full blok -> slot forward)"
declare -a RP
for i in 0 1 2 3; do
  "$PEER" --role relay --node "r$i" --source-id src >"$TMP/r$i.out" 2>&1 & RP[$i]=$!
done
sleep 1

echo ">>> izleyici (canli video kur)"
"$PEER" --role viewer --channel "$CH" --out "$OUT" --live --secs 14 >"$TMP/v.out" 2>&1 & VIEWER=$!

wait "$VIEWER"; VEXIT=$?
echo "--- izleyici ---"; grep -E "aktif parent|video\(canli\)|SONUC" "$TMP/v.out" | sed 's/^/    /'

MINSEQ=$(grep -m1 '^MINSEQ=' "$TMP/v.out" | cut -d= -f2 | tr -d '\r\n')
BYTES_OK=0; DEC_OK=0
if [ -n "$MINSEQ" ] && [ -s "$OUT" ]; then
  OFFSET=$((MINSEQ * B)); OUTLEN=$(wc -c < "$OUT")
  echo ">>> bayt-tam karsilastirma (ham source akisi offset $OFFSET vs izleyici ciktisi)"
  if cmp -s <(tail -c +$((OFFSET + 1)) "$RAW" | head -c "$OUTLEN") "$OUT"; then echo "    cmp: BAYT-TAM esit"; BYTES_OK=1; else echo "    cmp: FARKLI"; fi
  echo ">>> geri kurulan canli video cozulebilir mi"
  if ffmpeg -v error -i "$OUT" -f null - 2>"$TMP/dec.err"; then DEC_OK=1; echo "    decode: hatasiz"; else echo "    decode HATASI:"; head -2 "$TMP/dec.err" | sed 's/^/      /'; fi
  ffprobe -hide_banner -v error -select_streams v:0 -show_entries stream=codec_name,width,height,nb_read_packets -count_packets -of default=noprint_wrappers=1 "$OUT" 2>/dev/null | sed 's/^/    /'
else
  echo "    izleyici cikti uretmedi"
fi

taskkill //F //IM tracker.exe   >/dev/null 2>&1
taskkill //F //IM mesh_node.exe >/dev/null 2>&1
taskkill //F //IM ffmpeg.exe    >/dev/null 2>&1
rm -rf "$TMP"
if [ "${VEXIT:-1}" -eq 0 ] && [ "$BYTES_OK" -eq 1 ] && [ "$DEC_OK" -eq 1 ]; then
  echo "SONUC: PASS — canli ekran, source->relay->izleyici FEC mesh'ten bayt-tam ve cozulebilir gecti."
  exit 0
else
  echo "SONUC: FAIL"; exit 1
fi
