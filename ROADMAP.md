# ROADMAP — Merkeziyetsiz P2P Canlı Yayın Platformu

Bu belge; **tamamlanan işleri (kanıtlarıyla)**, **kilitlenen kararları** ve **sonraki fazların
planını** özetler. Mimari detay: [ARCHITECTURE.md](ARCHITECTURE.md). Fizibilite: [FIZIBILITE.md](FIZIBILITE.md).
Çalışan kod ve kabul testleri: [mvp0/README.md](mvp0/README.md).

> Yöntem: her adım "çalıştırılabilir kanıt" ile kapatıldı (test çıktısı / gözlemlenen davranış).
> Hiçbir katman "kod doğru görünüyor" seviyesinde bırakılmadı.

---

## 1) Tamamlanan fazlar (kanıtlanmış)

### Faz 0 — Fizibilite (karar öncesi ölçüm)
- `p2p_feasibility.py` (Monte Carlo): arz/talep, churn, gecikme, NAT/TURN modellendi.
- Bulgu: bant darboğaz **değil** (fiber azınlık taşır); gerçek 2 katil **churn** (tek-ağaçta
  ~12 donma/saat) ve **NAT** (trafiğin ~%64'ü TURN → "sunucusuz" tek başına çöker).
- Çözüm ölçüldü: **multi-parent FEC (k=8/m=6)** churn'ü 12→0.01 donma/saat'e indirir (+%33 bant).
- `spike-webrtc/spike.js` (gerçek WebRTC): FEC mesh churn'ü 5s→0 donma; `nat_classify.js`
  (gerçek STUN): bu ağ Cone NAT, hole-punching çalışır.

### Faz 1 — Motor çekirdeği (`mvp0/peer-engine`, `mvp0/tracker`)
- Rust: `crypto` (Ed25519 + BLAKE3, self-sovereign), `chunk` (imzalı Manifest + Shard),
  `fec` (Reed-Solomon), `buffer` (izleyici zero-trust assembler), `mesh` (repair politikası),
  `ingest` (H.264 chunk'lama), `transport` (trait + Loopback). **24 birim testi geçiyor.**
- Go tracker (stdlib TCP, satır-JSON): swarm + QoS parent seçimi + `signal` relay. Medya taşımaz.

### Faz 2 — Dağıtık mesh + canlı repair
- WebRTC taşıma (webrtc-rs 0.17): tek-hop + çok-parent mesh; RELAY öldür → %100 süreklilik/0 donma.
- Dağıtık signaling: ayrı process'ler tracker `signal` relay'i üzerinden bağlandı.
- Mesh repair: `MeshManager` + `repair_demo` (kümülatif kayıpta %75→%100).
- Canlı repair (`peer_node` + `run_repair_live.sh`): `RTCPeerConnectionState::Disconnected` →
  tracker'dan yedek → terfi → yayın sürer.
- Birleşik (`mesh_node` + `run_mesh_repair_live.sh`): 4 parent FEC + 2 canlı repair → %100/0 donma.

### Faz 3 — Gerçek video (NVENC ingest → dağıtık mesh → canlı yakalama)
- NVENC H.264 ingest (`ingest_demo` + `run_ingest.sh`): RTX 3060 encode → FEC(6,4), shard düşür
  → bayt-tam + ffmpeg ile çözülebilir.
- Gerçek video → dağıtık mesh (`mesh_node --source` + `run_video_mesh.sh`): 62/62 chunk bayt-tam.
- Gerçek zamanlı ekran yakalama (`capture_ingest` + `run_capture.sh`): gdigrab → NVENC → canlı
  pipe → 741 blok bayt-tam.
- **Canlı ekran → dağıtık source→relay→izleyici mesh** (`mesh_node` source/relay +
  `run_capture_mesh.sh`): tek source yakalar+imzalar, relay'ler slot forward eder, izleyici FEC ile
  341 blok bayt-tam + çözülebilir video kurar. Tek `block_seq` senkron sorununu çözer.

---

## 2) Kilitlenen kararlar (değişmez omurga)

**Ürün kararları (kullanıcı):**
1. **Kimlik = self-sovereign** — kanal ID = yayıncı Ed25519 pubkey'i; URL trust anchor; hesap yok.
2. **Gecikme = ultra-düşük ~1s** — cut-through relay (relay buffer ~0), izleyici ~200ms buffer,
   derinlik ≤~5–6, LL profili k=6/m=4 ile başla.
3. **Teşvik = saf QoS önceliği** (token yok); katkı raporu MVP'de yumuşak → MVP-1'de imzalı makbuz.
4. **Codec = H.264 donanım NVENC** (B-frame yok, CBR, intra-refresh); AV1 yok. (Donanım: RTX 3060.)
5. **Moderasyon = yayıncı-lokal imzalı kara liste**. UYARI: yasadışı içerik operatör sorumluluğunu
   çözmez → **hukuk danışmanı şart** (mimari değil, hukuk sorunu).

**Mimari kararlar (ölçümle):**
- Tek-ağaç DEĞİL → **multi-parent RS(k,m) FEC mesh**; churn'ü FEC + repair birlikte örter.
- **TURN/edge gün-1** — saf P2P "sunucusuz" değil "sunucu-az"; NAT bir kısmı delinemiyor.
- **Zero-trust** — blok başına 1 Ed25519 imza + BLAKE3 shard hash; her hop forward'tan önce doğrular.
- **Tek kaynak / block_seq** — canlı yayında block_seq'i tek broadcaster tanımlar, relay'ler forward
  eder (bağımsız yakalamalar deterministik değil → FEC birleşmez).

---

## 3) Sonraki fazlar (planlanan)

### Faz 4 — Canlı repair (sürekli akış)
- Source'u yakalama hızına **pace'le** (burst değil sürekli akış) → stream repair penceresinden
  (~5s ICE tespit) uzun olsun.
- Yedek relay + kill → düşen relay canlı akışta onarılsın (churn hikâyesini canlı videoda birleştirir).
- Kabul: canlı yakalama sırasında relay öldür → izleyici 0 donma ile sürdürsün.

### Faz 5 — Tarayıcı erişimi (WebSocket adaptörü)
- Tracker'a WebSocket çerçeveleme (mevcut satır-JSON protokolü aynı; sadece taşıma).
- Tarayıcı izleyici (WebRTC DataChannel + WASM ya da JS motor): mesh'e tarayıcıdan katılım.
- Kabul: tarayıcı sekmesi kanala bağlanıp video oynatsın.

### Faz 6 — Edge / TURN (NAT + hibrit)
- `pion/turn` edge node: symmetric/CGNAT/UDP-bloklu peer'lar için gerçek TURN relay.
- Cold-start seeder + super-relay: swarm küçükken / supernode açığında edge shard enjekte etsin.
- NAT sınıflandırıcıyı client telemetrisine göm → gerçek TURN oranını sahadan ölç.
- Kabul: symmetric NAT arkasındaki bir peer TURN üzerinden bağlanıp yayın alsın.

### Faz 7 — ABR (uyarlanır bitrate)
- Çoklu kalite katmanı (simulcast/SVC), her katman ayrı FEC; izleyici downlink'ine göre seçsin.
- Kabul: düşük downlink'li izleyici otomatik düşük katmana insin, donmasın.

### Faz 8 — Üretim sertleştirme
- Kimlik/keşif katmanı (pubkey slug → kullanıcı-dostu isim; phishing'e karşı).
- Katkı için imzalı makbuz (downstream "Y'den X aldım" imzalar) → QoS'u oyuna karşı sertleştir.
- Parent çeşitliliği/anti-korelasyon (konsantrasyon riski), supernode katmanı.
- Çok-bölge edge (Anycast/GeoDNS), gözlemlenebilirlik, kötüye kullanım/moderasyon akışı.

---

## 4) Bilinen sınırlar / teknik borç

- **Aynı makine (localhost)** — gerçek NAT/çok-makine testi yok (NAT ayrı ölçüldü).
- **Burst teslim** — source yakalanan akışı hızlı gönderir; gerçek zaman-pace'li değil (Faz 4).
- **Demo sadeleştirmeleri** — parent'lar aynı SEED ile imzalıyor; üretimde relay'ler yeniden
  imzalamadan forward eder (doğrulama modeli aynı). Sabit blok boyutu (NAL-hizalı değil).
- **Gerçek zamanlı playout/gösterim yok** — kanıtlar bayt-tam + ffmpeg çözülebilirlik seviyesinde.
- **`.gitignore` tuzağı (düzeltildi)** — Go `bin/` kuralı Rust `src/bin/`'i yok sayıyordu;
  `/bin/` olarak kök seviyeye sabitlendi.
