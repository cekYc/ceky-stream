#!/usr/bin/env bash
# GERCEK ZAMANLI EKRAN YAKALAMA -> NVENC H.264 -> CANLI FEC boru hatti -> gecerli video.
# ffmpeg gdigrab ekran yakalar, h264_nvenc (dusuk-gecikme) ile encode eder, stdout'a AKITIR;
# capture_ingest stdin'i canli okur, bloklara boler, FEC(6,4) + 1 shard dusurur, geri kurar.
set -u
cd "$(dirname "$0")" || exit 1

CAP=peer-engine/target/debug/capture_ingest.exe
TMP=$(mktemp -d)
RAW="$TMP/raw.h264"
OUT="$TMP/out.h264"

echo ">>> Gercek zamanli EKRAN YAKALAMA (gdigrab, 30fps, 3s) -> NVENC H.264 (LL) -> canli pipe"
ffmpeg -hide_banner -loglevel error \
  -f gdigrab -framerate 30 -i desktop -t 3 \
  -vf "scale=1280:720,format=yuv420p" \
  -c:v h264_nvenc -preset p1 -tune ull -bf 0 -rc cbr -b:v 8M -g 60 \
  -f h264 - | "$CAP" --raw "$RAW" --out "$OUT" --block 4096
CEXIT=${PIPESTATUS[1]}

echo ">>> yakalanan: $(wc -c < "$RAW" 2>/dev/null) bayt"
echo ">>> bayt-tam karsilastirma (canli girdi vs geri kurulan)"
if cmp -s "$RAW" "$OUT"; then echo "    cmp: BAYT-TAM esit"; BYTES_OK=1; else echo "    cmp: FARKLI"; BYTES_OK=0; fi
echo ">>> geri kurulan canli video cozulebilir mi (ffmpeg tam decode)"
if ffmpeg -v error -i "$OUT" -f null - 2>"$TMP/dec.err"; then
  DEC_OK=1; echo "    decode: hatasiz (tum kareler)"
else
  DEC_OK=0; echo "    decode HATASI:"; head -3 "$TMP/dec.err" | sed 's/^/      /'
fi
ffprobe -hide_banner -v error -select_streams v:0 \
  -show_entries stream=codec_name,width,height,nb_read_packets -count_packets \
  -of default=noprint_wrappers=1 "$OUT" 2>/dev/null | sed 's/^/    /'

rm -rf "$TMP"
if [ "${CEXIT:-1}" -eq 0 ] && [ "$BYTES_OK" -eq 1 ] && [ "$DEC_OK" -eq 1 ]; then
  echo "SONUC: PASS — canli ekran yakalama (NVENC) FEC boru hattindan bayt-tam ve cozulebilir gecti."
  exit 0
else
  echo "SONUC: FAIL"; exit 1
fi
