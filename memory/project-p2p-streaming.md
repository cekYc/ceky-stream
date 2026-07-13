---
name: project-p2p-streaming
description: Kullanıcının kurmak istediği merkeziyetsiz P2P canlı yayın platformu (Twitch/Kick alternatifi) ve mühendislik kararları
metadata:
  type: project
---

Kullanıcı, Twitch/Kick'in merkezi sunucu çiftliklerini eleyen, gücü izleyicilere dağıtan (P2P mesh) bir canlı yayın platformu kuruyor. Çalışma dizini: `C:\Users\cekyy\Desktop\Yeni klasör`.

Mimari niyet: P2P mesh data plane (Rust), signaling/tracker (Go), GPU encode (H.264/AV1), WebRTC/UDP taşıma, STUN hole-punching.

**Adım 1 (fizibilite — TAMAMLANDI):** `p2p_feasibility.py` simülasyonu çalıştırıldı, karar `FIZIBILITE.md`'de. Bulgular:
- Arz/talep her senaryoda >1 (fiber azınlık free-rider'ları taşıyor) → bant darboğaz DEĞİL.
- Gerçek 2 katil: **churn** (tek-parent ağaçta ~12 donma/saat) ve **NAT** (trafiğin ~%64'ü TURN relay → "sunucusuz" hedefi tek başına çöker).
- Çözüm: **multi-parent mesh + FEC (k=8/m=6)** churn'ü 12→0.01 donma/saat'e indirir, +%33 bant; TURN için hibrit/edge zorunlu.

**Adım 2 (WebRTC spike — TAMAMLANDI):** `spike-webrtc/spike.js` gerçek node-datachannel DataChannel'ları üzerinde churn testi: yayın ortasında 1 relay öldürülünce tek-parent %50 süreklilik/5s donma, multi-parent FEC (k=4/m=3) %100 süreklilik/0s donma (bayt bayt doğrulandı). FEC mesh tezi ampirik onaylandı.

**Adım 2(a) (NAT spike — TAMAMLANDI):** `spike-webrtc/nat_classify.js` ham STUN ile NAT mapping-behavior testi (bağımsız, dgram). Bu ağ: Cone (EIM) + public IP `78.190.197.188`, CGNAT yok → hole-punching çalışır, TURN gerekmez. SINIRLI: tek makine = tek veri noktası; popülasyon symmetric/CGNAT oranını (asıl TURN faturası) vermez — araç telemetriyle dağıtılırsa ölçer.

**Karar (kullanıcı):** Adım 2 prototipi WebRTC ile (hızlı, tarayıcı erişimi); **üretim mimarisi kesinlikle hibrit** (Rust veri düzlemi çekirdeği + WebRTC köprü).

**Üretim mimarisi (TASARLANDI):** `ARCHITECTURE.md` — kontrol düzlemi Go (tracker/identity/coordinator, medya taşımaz), veri düzlemi Rust (multi-parent RS(k,m) FEC mesh, cut-through relay), edge=TURN+seeder+super-relay. Chunk: blok başına 1 Ed25519 imza + BLAKE3 shard hash (zero-trust).

**5 ürün kararı KİLİTLENDİ:**
1. Kimlik = self-sovereign (hesapsız, kanal ID = yayıncı Ed25519 pubkey, URL trust anchor).
2. Gecikme = ultra-düşük **~1s** → cut-through relaying, kare-seviyesi blok, derinlik ≤~5-6, **izleyici-only ~200ms jitter/FEC buffer**, LL profili k=6/m=4 (1.5x) ile başla.
3. Teşvik = saf QoS önceliği (token yok); katkı raporu MVP'de yumuşak, MVP-1'de imzalı makbuz.
4. Codec = H.264 donanım NVENC (B-frame yok, CBR, intra-refresh); AV1 yok. Donanım: RTX 3060 Mobile.
5. Moderasyon = yayıncı-lokal imzalı kara liste; **yasadışı içerik sorumluluğunu çözmez (hukuk danışmanı şart)**.

**Why:** ~1s hedefi + H.264 buffer boyutlarını belirler; bu kararlar olmadan Rust peer motoru yeniden yazılır.
**How to apply:** Peer motoru: cut-through (relay buffer ~0, sadece hash-doğrula-ilet), izleyici ~200ms buffer, NVENC LL config. Bkz [[p2p-feasibility-numbers]].

**MVP-0 iskeleti (KURULDU + DOĞRULANDI):** `mvp0/` altında.
- `mvp0/tracker/` Go signaling (stdlib TCP, satır-JSON; build OK, smoke test PASS: publish→watch→parents QoS sıralı döndü). WebSocket adaptörü MVP-1.
- `mvp0/peer-engine/` Rust: crypto(Ed25519+BLAKE3), chunk(imzalı Manifest+Shard), fec(Reed-Solomon k,m), buffer(izleyici zero-trust assembler), transport(trait+Loopback), main(demo). **16/16 cargo test geçti**; demo spike sonucunu üretim motoruyla üretti (tek-parent %50/donar, k=6/m=4 %100/0 donma).
- **WebRTC KANITLANDI (tek-hop + çok-parent mesh):** opsiyonel `webrtc-transport` feature, webrtc-rs 0.17.1.
  - `examples/webrtc_loopback.rs`: iki in-process PC, tek DataChannel; imzalı Manifest + 5/6 shard geçti, FEC kurtardı: PASS.
  - `examples/webrtc_mesh.rs`: **çok-parent FEC mesh gerçek WebRTC'de** — kaynak→6 relay→izleyici, 13 kenar/26 PC, blok 60'ta RELAY_0 PeerConnection'ları gerçekten kapatıldı → izleyici %100 süreklilik/0 donma, 660/720 shard (öldürme gerçekti), bayt-doğru: PASS.
  - webrtc bu ortamda derleniyor (~58s ilk, sonra ~12s). Windows notu: mutlak yolda ö karakteri Bash `cd`'yi bozuyor → **göreli yol kullan**; çalışma dizini turlar arası sıfırlanabiliyor.
- **Dağıtık tracker signaling KANITLANDI:** `src/bin/peer_node.rs` (rol: broadcaster/viewer, tokio TCP tracker-client + WebRTC) + `mvp0/run_distributed.sh`. Tracker + yayıncı + izleyici 3 ayrı process; SDP offer/answer Go tracker'ın `signal` relay'i üzerinden değişildi (tracker medya taşımaz). Self-sovereign: kanal slug = yayıncı pubkey (`Identity::from_seed`), izleyici `verifying_key_from_slug` ile pubkey'i kurup imzayı doğruladı. Sonuç: 60/60 blok bayt-doğru, SONUC: PASS. Not: cross-process için `MulticastDnsMode::Disabled` (ham IP adayı). Çekirdek test 17/17.
- **Mesh repair KANITLANDI:** `src/mesh.rs` `MeshManager` (aktif slot + yedek havuz, `repair()` terfi; 4 unit test) + `src/bin/repair_demo.rs`. k=6/m=4, blok 30/60/90'da 3 farklı slot öldür (kümülatif 3 > FEC toleransı 2): repair-KAPALI %75 (30 blok donuk), repair-AÇIK 3 onarım → %100/0 donma. Çekirdek test 21/21. (Not: Loopback `kind`'i ayrı taşır — demo'da `frame()` ile veriye kind eklemek manifest/shard parse'ını bozar; bir kez bu hatayı yapıp düzelttim.)
- **CANLI mesh repair KANITLANDI:** `peer_node` izleyici artık `on_peer_connection_state_change` ile parent düşüşünü (`Disconnected/Failed/Closed`) algılıyor → tracker'dan `watch` ile taze aday isteyip ölü parent'ı `dead` sete koyuyor → yedek parent'a yeni PeerConnection kurup terfi ediyor. `run_repair_live.sh`: tracker + parent1(base 0) + parent2(base 1e6, yedek) + izleyici; parent1 process'i öldürülüyor → izleyici Disconnected algılayıp parent2'ye terfi → repair sonrası 23 yeni blok bayt-doğru → PASS. `peer_node`'a `--mode simple|repair` ve `--base` eklendi (simple = eski `run_distributed.sh`, hâlâ PASS). İki parent aynı SEED ile imzalıyor (channel=slug) ama distinct rastgele node peerId ile kayıt oluyor. Not: cross-process WebRTC framing = DataChannel'da `[kind baytı][payload]` (Loopback'ten farklı; orada kind ayrı arg).
- **BİRLEŞİK CAPSTONE KANITLANDI (çok-parent FEC + canlı repair, dağıtık):** `src/bin/mesh_node.rs` (parent+viewer rolleri) + `mvp0/run_mesh_repair_live.sh`. k=4/m=2 (tolerate 2), 4 aktif + 2 yedek parent (p0..p5, ayrı process). Parent'lar duvar-saati hizalı `block_seq` (`now/BLOCK_MS`, pencere sınırına hizalı) ile senkron; her parent izleyicinin atadığı tek slot'un shard'ını yollar. İzleyici FEC ile birleştirir; p0 ve p1 öldürülünce FEC maskeler + tracker havuzundan p4/p5 terfi eder. Sonuç: **241 blok, süreklilik %100, 2 repair, 0 doğrulama hatası, PASS.** buffer.rs'e süreklilik ölçümü için `min_seq`/`max_seq` eklendi (çekirdek 21/21). Churn hikâyesi uçtan uca tamamlandı.
- **NVENC H.264 INGEST KANITLANDI:** Ortamda ffmpeg 8.1.1 + **RTX 3060 Laptop GPU** + `h264_nvenc` + ffprobe VAR (bu makinede NVENC gerçekten çalışıyor, 18x realtime). `src/ingest.rs` (`split_blocks`, `count_nals`; 3 test) + `src/bin/ingest_demo.rs` + `mvp0/run_ingest.sh`. Akış: ffmpeg h264_nvenc (LL: preset p1/tune ull, B-frame yok, CBR) ile 1280x720 encode → 3.08MB Annex-B (246 NAL) → 3007 blok, FEC(4,2), her blokta 1 shard düşür → motor 3007/3007 kurtardı, **bayt-tam** → ffmpeg decode hatasız (120 kare) + ffprobe geçerli. buffer.rs'e opt-in `keep_output()`/`take_output()` eklendi (izleyici dosyayı geri kursun). Çekirdek test **24/24**.
- **UÇTAN UCA BİRLEŞİK KANITLANDI (gerçek video → dağıtık mesh + repair):** `mesh_node`'a `--source <h264>` (parent'lar `produce()` yerine `chunk[seq mod N]` yollar) + `--out/--chunks` (izleyici video kurar) eklendi; `buffer.rs` `keep_output()` kullanıldı. `mvp0/run_video_mesh.sh`: NVENC 320x240 H.264 (125808 bayt, 62 chunk) → tracker + 6 parent (kaynak) + izleyici; p0+p1 öldürülünce FEC maskeler + p4/p5 terfi → izleyici **62/62 chunk, bayt-tam** yeniden kurdu → `cmp` bayt-tam eşit + ffmpeg decode hatasız (h264 320x240). SONUC: PASS. Sentetik mesh demo (`--source`/`--out` yok) da hâlâ PASS (regresyon yok). **Tüm boru hattı baştan sona kanıtlandı.**
- **GERÇEK ZAMANLI EKRAN YAKALAMA KANITLANDI:** Ortamda gdigrab VE ddagrab çalışıyor (gerçek ekran yakalanıyor). `src/bin/capture_ingest.rs` (core bin): stdin'i CANLI okur, bloklara böler, FEC(6,4)+shard düşürme+geri kurma; ham girdiyi tee'ler. `mvp0/run_capture.sh`: `ffmpeg -f gdigrab -i desktop → h264_nvenc (LL) → stdout | capture_ingest`. Sonuç: 741 blok (3.03MB), 741/741 kurtarıldı, cmp bayt-tam eşit, ffmpeg decode hatasız (h264 1280x720). SONUC: PASS. Bu **tek-kaynak canlı ingest**; dağıtık mesh'e canlı yakalamayı bağlamak source→relay forward modeli gerektirir (bağımsız yakalamalar deterministik değil → FEC birleşmez).
- **CANLI EKRAN → DAĞITIK SOURCE→RELAY→İZLEYİCİ MESH KANITLANDI:** `mesh_node`'a `source` ve `relay` rolleri eklendi (izleyici rolü aynen kullanıldı). source: ekranı canlı yakalar (stdin, ffmpeg gdigrab→NVENC pipe), FEC+imzalar, tek `block_seq` ile TÜM relay'lere yayar (`build_frames`); hello ile kaydolur (KANAL YOK → viewer aday listesinde görünmez); `--relays N` kadar bağlantı bekleyip yakalar; `--raw` ile ham akışı tee'ler. relay: source'tan full blok alır, izleyicinin atadığı SLOT'un shard'ını + manifest'i cut-through forward eder. **Yarış düzeltmesi:** relay source'a ancak izleyici want'ını aldıktan SONRA bağlanır (source'un `ready` sayacı tam-köprülü relay'leri sayar). Viewer'a `--live` (doğrusal akış çıktısı, MINSEQ) ve `--secs` (değerlendirme süresi) eklendi. `mvp0/run_capture_mesh.sh`: tracker+source(ffmpeg pipe)+4 relay+viewer → 341 blok [0..340], cmp bayt-tam eşit, ffmpeg decode hatasız (h264 1280x720). SONUC: PASS. Regresyon yok (sentetik + dosya-video demoları hâlâ PASS).
  - Sıradaki (ürün seçimi): **canlı repair** (düşen relay+yedek; sürekli/pace'li akış gerektirir çünkü mevcut yakalama tek-atış burst, repair penceresinden kısa); veya tracker WebSocket adaptörü (tarayıcı); veya pion/turn edge (NAT/hibrit); veya ABR kalite katmanları.
- WebRTC kasıtlı stub: `Transport` trait sınırında. Sıradaki: webrtc-rs'i trait'e tak + NVENC ingest. Bkz `mvp0/README.md`, `mvp0/PROTOCOL.md`.

**Why:** Saf P2P "sunucusuz" söylemi NAT ve churn yüzünden gerçekçi değil; sayılarla doğrulandı.
**How to apply:** Yeni tasarım önerilerinde tek-ağaç değil multi-parent FEC mesh varsay; TURN/edge'i gün-1 planla. Bkz [[p2p-feasibility-numbers]].
