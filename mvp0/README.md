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
| NVENC H.264 ingest, ABR, edge/TURN | ⏳ MVP-1 |

## Çalıştır

```bash
# Rust motoru — testler + demo
cd peer-engine
cargo test          # 21 test: kripto, FEC, zero-trust, manifest-forge, slug→pubkey, mesh repair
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
```

## Kabul testi (durum)

`cargo run --bin demo` — yayının ortasında 1 relay öldürülür:

| kol | süreklilik | donma |
|---|---|---|
| tek-parent (FEC yok) | %50 | donar |
| multi-parent FEC k=6/m=4 | %100 | 0 donma |

Spike ile aynı sonuç, ama bu kez **üretim motoru**: gerçek RS + imzalı manifest + hash doğrulama.

## Sıradaki (MVP-0 → MVP-1)

1. ✅ Canlı mesh repair çalışıyor (`peer_node` + `run_repair_live.sh`: `RTCPeerConnectionState::Disconnected` → tracker'dan yedek iste → terfi → yayın sürer, gerçek WebRTC + tracker, ayrı process'ler). Sırada: çok-parent FEC mesh'i dağıtık signaling + repair ile birleştir (tüm churn hikâyesi tek dağıtık kurulumda, 0 donma).
2. Tracker'a **WebSocket** adaptörü (tarayıcı peer'ları).
3. **NVENC H.264** ingest (LL config: B-frame yok, CBR, intra-refresh) → gerçek video.
4. **Mesh repair**: düşen parent yerine yedek aday terfi (parent çeşitliliği).
5. **pion/turn** edge node + cold-start seeder (hibrit).
