#!/usr/bin/env bash
# NVENC H.264 ingest -> P2P FEC boru hatti -> bayt-tam + cozulebilir geri kurma.
# 1) ffmpeg h264_nvenc (RTX 3060, dusuk-gecikme config) ile encode
# 2) ingest_demo: FEC(6,4), her blokta 1 shard dusuk, motorla geri kur
# 3) cmp (bayt-tam) + ffmpeg decode (gecerli/cozulebilir H.264 mu)
set -u
cd "$(dirname "$0")" || exit 1

INGEST=peer-engine/target/debug/ingest_demo.exe
TMP=$(mktemp -d)
NV="$TMP/nvenc.h264"
RC="$TMP/recovered.h264"

echo ">>> NVENC H.264 encode (RTX 3060; preset p1 / tune ull, B-frame yok, CBR 6M)"
ffmpeg -y -hide_banner -loglevel error \
  -f lavfi -i testsrc2=size=1280x720:rate=30 -t 4 \
  -c:v h264_nvenc -preset p1 -tune ull -bf 0 -rc cbr -b:v 6M -g 60 \
  -f h264 "$NV" || { echo "NVENC encode FAIL"; rm -rf "$TMP"; exit 1; }
echo "    encode edildi: $(wc -c < "$NV") bayt"

echo ">>> FEC boru hatti (blok basina 1 shard dusuk) -> geri kurma"
"$INGEST" --in "$NV" --out "$RC" | sed 's/^/    /'
IEXIT=${PIPESTATUS[0]}

echo ">>> bayt-tam karsilastirma"
if cmp -s "$NV" "$RC"; then echo "    cmp: BAYT-TAM esit"; BYTES_OK=1; else echo "    cmp: FARKLI"; BYTES_OK=0; fi

echo ">>> geri kurulan dosya gercekten cozulebilir mi (ffmpeg tam decode)"
if ffmpeg -v error -i "$RC" -f null - 2>"$TMP/dec.err"; then
  DEC_OK=1; echo "    decode: hatasiz (tum kareler cozuldu)"
else
  DEC_OK=0; echo "    decode HATASI:"; head -3 "$TMP/dec.err" | sed 's/^/      /'
fi
echo "    ffprobe (geri kurulan):"
ffprobe -hide_banner -v error -select_streams v:0 \
  -show_entries stream=codec_name,width,height,nb_read_packets -count_packets \
  -of default=noprint_wrappers=1 "$RC" | sed 's/^/      /'

rm -rf "$TMP"
if [ "${IEXIT:-1}" -eq 0 ] && [ "$BYTES_OK" -eq 1 ] && [ "$DEC_OK" -eq 1 ]; then
  echo "SONUC: PASS — NVENC H.264, P2P FEC boru hattindan bayt-tam ve cozulebilir gecti."
  exit 0
else
  echo "SONUC: FAIL"
  exit 1
fi
