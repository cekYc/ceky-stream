# MVP-0 — P2P Canlı Yayın İskeleti

Doğrulanmış mimarinin (bkz. [../ARCHITECTURE.md](../ARCHITECTURE.md)) çalışan ilk iskeleti.
Kilitli kararlar: self-sovereign kimlik, ~1s gecikme (cut-through), saf QoS, H.264/NVENC, lokal moderasyon.

## Yapı

```
mvp0/
  tracker/        Go — signaling/tracker (kontrol düzlemi, medya taşımaz)
  peer-engine/    Rust — peer motoru çekirdeği
    src/crypto.rs   Ed25519 kimlik + BLAKE3 (self-sovereign)
    src/chunk.rs    Manifest (blok başına 1 imza) + Shard tel formatı
    src/fec.rs      Reed-Solomon(k,m) — spike XOR'unun üretim hali
    src/transport.rs Transport trait + in-process Loopback (webrtc-rs sonra)
    src/buffer.rs   izleyici assembler — zero-trust doğrula + yeniden inşa
    src/main.rs     demo: spike'ın gerçek motor içindeki hali
  PROTOCOL.md     kontrol (JSON) + veri (binary) format referansı
```

## Ne gerçek, ne stub

| Bileşen | Durum |
|---|---|
| Chunk/Manifest + Ed25519 imza + BLAKE3 zero-trust | ✅ gerçek + testli |
| Reed-Solomon(k,m) FEC encode/decode | ✅ gerçek + testli |
| İzleyici yeniden-inşa + sahte-shard düşürme | ✅ gerçek + testli |
| Cut-through relay forward | ✅ gerçek (Loopback üzerinde) |
| Go tracker: swarm + QoS parent seçimi + signal relay | ✅ gerçek + çalışır |
| WebRTC taşıma (webrtc-rs 0.17) | ✅ çok-parent FEC mesh gerçek WebRTC'de kanıtlandı — 26 PC, RELAY_0 öldür → %100 süreklilik/0 donma |
| Dağıtık signaling (ayrı process'ler, tracker `signal` relay) | ✅ `peer_node` + `run_distributed.sh`: yayıncı↔izleyici tracker üzerinden bağlandı, 60/60 blok bayt-doğru |
| Mesh repair politikası (yedek terfi) | ✅ `MeshManager` + `repair_demo`: 3 kümülatif kayıpta repair-kapalı %75, repair-açık %100 |
| Canlı repair (gerçek WebRTC + tracker) | ✅ `peer_node` + `run_repair_live.sh`: parent process öldür → izleyici `Disconnected` algıla → tracker'dan yedek → terfi → yayın sürer |
| **Çok-parent FEC + canlı repair (birleşik, dağıtık)** | ✅ `mesh_node` + `run_mesh_repair_live.sh`: 4 parent'tan FEC, 2 parent öldür → **süreklilik %100 (0 donma) + 2 repair**, 0 doğrulama hatası |
| **NVENC H.264 ingest (gerçek video → FEC)** | ✅ `ingest` + `ingest_demo` + `run_ingest.sh`: RTX 3060 NVENC → FEC(6,4), 1 shard düşür → bayt-tam + ffmpeg ile çözülebilir |
| **Gerçek video → dağıtık mesh + repair (UÇTAN UCA)** | ✅ `mesh_node --source` + `run_video_mesh.sh`: NVENC video → 4 parent FEC, 2 öldür → izleyici **bayt-tam + çözülebilir** video kurdu |
| **Gerçek zamanlı ekran yakalama → NVENC → canlı FEC** | ✅ `capture_ingest` + `run_capture.sh`: gdigrab ekran → NVENC → canlı pipe → 741 blok bayt-tam + çözülebilir |
| **Canlı ekran → dağıtık source→relay→izleyici mesh** | ✅ `mesh_node` source/relay + `run_capture_mesh.sh`: gerçek ekran → NVENC → tek source → 4 relay FEC → izleyici **bayt-tam + çözülebilir** video |
| Canlı repair (sürekli akış), ABR, pion/turn edge, WS adaptörü | ⏳ sırada |

## Çalıştır

```bash
# Rust motoru — testler + demo
cd peer-engine
cargo test          # 24 test: kripto, FEC, zero-trust, manifest-forge, slug→pubkey, mesh repair, ingest
cargo run --bin demo
cargo run --bin repair_demo         # mesh repair: repair-kapali %75 vs repair-acik %100
cargo run --example webrtc_loopback --features webrtc-transport   # tek-hop: gercek DataChannel + FEC
cargo run --example webrtc_mesh --features webrtc-transport        # cok-parent mesh: relay oldur -> 0 donma
cargo build --bin peer_node --features webrtc-transport            # dagitik peer node

# Go tracker
cd tracker
go build -o tracker.exe .
./tracker.exe       # :7000 dinler

# Dagitik signaling: tracker + yayinci + izleyici (3 ayri process)
bash mvp0/run_distributed.sh   # -> izleyici: 60/60 blok, SONUC: PASS

# Canli mesh repair: parent1 oldur -> izleyici tracker'dan yedege (parent2) terfi eder
bash mvp0/run_repair_live.sh   # -> izleyici: repair sonrasi yeni blok, SONUC: PASS

# Birlesik: cok-parent FEC + canli repair (6 parent + izleyici, 2 parent oldur)
bash mvp0/run_mesh_repair_live.sh   # -> sureklilik %100, 2 repair, SONUC: PASS

# NVENC H.264 ingest: gercek video -> FEC boru hatti -> bayt-tam + cozulebilir
bash mvp0/run_ingest.sh   # -> ffmpeg h264_nvenc encode -> FEC -> cmp + decode, SONUC: PASS

# UCTAN UCA: gercek NVENC video -> dagitik FEC mesh + 2 repair -> gecerli video
bash mvp0/run_video_mesh.sh   # -> 6 parent + izleyici, 2 oldur -> bayt-tam + cozulebilir, PASS

# GERCEK ZAMANLI ekran yakalama -> NVENC -> canli FEC boru hatti (ffmpeg gerekir)
bash mvp0/run_capture.sh   # -> gdigrab ekran -> NVENC -> canli pipe -> bayt-tam + decode, PASS

# CANLI ekran -> dagitik source->relay->izleyici mesh (tek source, 4 relay forward)
bash mvp0/run_capture_mesh.sh   # -> gercek ekran mesh'ten bayt-tam + cozulebilir, PASS
```

## Kabul testi (durum)

`cargo run --bin demo` — yayının ortasında 1 relay öldürülür:

| kol | süreklilik | donma |
|---|---|---|
| tek-parent (FEC yok) | %50 | donar |
| multi-parent FEC k=6/m=4 | %100 | 0 donma |

Spike ile aynı sonuç, ama bu kez **üretim motoru**: gerçek RS + imzalı manifest + hash doğrulama.

## Sıradaki (MVP-0 → MVP-1)

1. ✅ Canlı ekran dağıtık source→relay→izleyici mesh'ten geçiyor (`mesh_node` source/relay rolleri + `run_capture_mesh.sh`: gerçek ekran → NVENC → tek source imzalar → 4 relay slot forward → izleyici FEC → bayt-tam + çözülebilir). Tek gerçek `block_seq` senkron sorununu çözdü. Sırada: **canlı repair** (düşen relay + yedek; sürekli/pace'li akış gerektirir — repair penceresinden uzun); veya **tracker WebSocket adaptörü** (tarayıcı); veya **pion/turn edge** (NAT/hibrit); veya **ABR** kalite katmanları.
2. Tracker'a **WebSocket** adaptörü (tarayıcı peer'ları).
3. **NVENC H.264** ingest (LL config: B-frame yok, CBR, intra-refresh) → gerçek video.
4. **Mesh repair**: düşen parent yerine yedek aday terfi (parent çeşitliliği).
5. **pion/turn** edge node + cold-start seeder (hibrit).
