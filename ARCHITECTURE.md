# Üretim Mimarisi — Merkeziyetsiz P2P Canlı Yayın

> Her karar, Adım 1–2'de **ölçülmüş** bir bulguya dayanıyor. Spekülasyon değil.
> Bağlam: [FIZIBILITE.md](FIZIBILITE.md), `p2p_feasibility.py`, `spike-webrtc/`.

## 0. Tasarımı bağlayan doğrulanmış kısıtlar

| Bulgu | Mimari sonucu |
|---|---|
| Ağ kendini besler ama fiber azınlığa yaslanır | Supernode katmanı + katkı-bilinçli peer seçimi (free-rider'a karşı) |
| Churn tek-ağaçta öldürür; FEC mesh çözer (5s→0s) | **Multi-parent RS(k,m) mesh** (k≈8, m≈6), tek ağaç YOK |
| NAT'ın bir kısmı delinemiyor → TURN şart | **Hibrit edge/TURN katmanı gün-1**, "sunucusuz" değil "sunucu-az" |
| Sığ ağaç gecikmeyi düşürür ama konsantrasyonu artırır | Sınırlı fanout + parent çeşitliliği (anti-korelasyon) |
| Kötü niyetli peer sahte paket sokabilir | **İmzalı manifest + shard hash** (blok başına 1 imza, zero-trust) |

## 1. Bileşen haritası

### Kontrol düzlemi — Go (veriyi ASLA taşımaz, "adres defteri")
- **Signaling/Tracker**: stateless, yatay ölçeklenir (LB arkası). WebSocket + goroutine/bağlantı.
  Görev: yayın kaydı, swarm üyeliği (kim X'i izliyor), peer tanıştırma (SDP/ICE), peer skor ipuçları.
  Depo: Redis (swarm üyeliği, efemeral) + küçük DB (yayın metadata).
- **Identity**: kanal = yayıncının Ed25519 public key'i. İzleyici bununla chunk imzalarını doğrular.
  Self-sovereign (key URL'de) veya hesap-bağlı — bkz. §8 açık karar.
- **Coordinator/Swarm optimizer**: yeni izleyiciye hangi parent'ları denemesi gerektiğini
  hesaplar (lokasyon/GeoIP + kapasite katmanı + mesh sağlığı). Tavsiye niteliğinde; peer'lar
  yeniden pazarlık edebilir. Parent çeşitliliğini zorlar (konsantrasyon riskine karşı).

### Veri düzlemi — Rust (peer motoru, asıl çekirdek)
Her peer şunları çalıştırır:
- **Taşıma**: tarayıcı peer'ları için WebRTC (`webrtc-rs`/`str0m`), native peer'lar için ham
  QUIC (`quinn`). İkisi de aynı chunk protokolünü taşır.
- **Mesh yöneticisi**: k parent tut + çocuklara servis et; join, parent seçimi, sağlık izleme,
  churn'de hızlı yeniden-parent.
- **FEC motoru**: gerçek **Reed-Solomon(k,m)** GF(256) üzerinde (`reed-solomon-simd`).
  Spike'taki XOR'un üretim hali. Her parent k shard'ın farklı bir altkümesini taşır.
- **Chunk store / jitter buffer**: son blokların ring buffer'ı, yeniden birleştirme, playout.
- **Kripto**: shard'ı kabul/forward etmeden ÖNCE Merkle/hash + Ed25519 imza doğrular (zero-trust).
- **Bant denetleyici**: konjesyon kontrolü, upload headroom ölçer, kaç çocuğa servis vereceğine
  karar verir (kapasite katmanı).

### Yayıncı ingest modülü — Rust (yayıncı makinesinde)
Capture (GPU) → **donanım encode (NVENC, H.264)** → **kare-seviyesi bloklara böl** →
**RS(k,m) FEC** → manifest imzala (Ed25519) → ilk-katman parent'lara push.

**Encoder config (~1s gecikme için kilitli):** H.264 High; NVENC preset P1–P3 + tuning
"ultra-low latency"; **B-frame YOK**, lookahead YOK, **CBR** (öngörülebilir bitrate →
öngörülebilir buffer); **intra-refresh** (IDR bitrate sıçramaları gecikme bütçesini patlatır,
intra-refresh keyframe maliyetini yayar); 1 ref frame; küçük VBV (~bitrate/fps ≈ 1 kare).
Not: 3060 Mobile'da NVENC ayrı bir ASIC bloğudur (CUDA/grafik çekirdeklerinden bağımsız) →
oyun yükü encode'u boğmaz; kullanıcının H.264 tercihi doğru. ABR/AV1 → MVP-1+.

### Edge/hibrit katman — "sunucusuz olmayan" kısım (maliyet merkezi)
Bölgesel edge node'ları **üç işi birden** yapar:
1. **TURN relay** — symmetric/CGNAT/UDP-bloklu kullanıcılar için (sınıflandırıcının ölçtüğü oran).
2. **Bootstrap seeder / fallback origin** — swarm küçükken (cold start) veya supernode arzı
   yetmezken edge doğrudan shard enjekte eder (CDN-benzeri). Her yayının başında arz/talep>1'i
   bu tutar.
3. **Super-relay** — mesh'te yüksek kapasiteli supernode olarak sayılır.
Boyutlandırma: TURN_oranı × bitrate + cold-start enjeksiyonu. Bölgesel (Anycast/GeoDNS).

## 2. Chunk/blok protokolü (kalbi)

```
Stream = Blok dizisi.  Blok = ~1/30s..birkaç yüz ms medya segmenti.
Her Blok:
  - medya baytları -> m DATA shard (eşit boy, padding'li)
  - RS(k,m)        -> (k-m) PARITY shard      [k toplam, herhangi m yeniden inşa eder]
  - Manifest: { stream_id, block_seq, layer, shard_hash[k] (BLAKE3), ts }
  - İmza: Ed25519(yayıncı_priv, Manifest)     [blok başına 1 imza — UCUZ]

Shard tel formatı:
  [stream_id][block_seq][layer][shard_idx][flags][manifest_ref][payload]
```

**Zero-trust doğrulama (her hop'ta):** peer gelen shard için kontrol eder →
`hash(shard) == manifest.shard_hash[idx]` VE `manifest imzası yayıncı pubkey ile geçerli`.
Sonuç: kötü niyetli peer ne sahte shard sokabilir (hash tutmaz) ne sahte manifest (imza tutmaz).
Tasarımın "sahte paket/zararlı yazılım sıkıştırılamasın" şartı, blok başına tek imzayla verimli
şekilde karşılanır. Manifest shard'lardan FARKLI parent'tan da gelebilir (derinlemesine savunma).

## 3. Mesh join / repair protokolü (churn — doğrulanmış kritik kısım)

**Join:**
1. İzleyici → Tracker: "X'i izliyorum". Tracker döner: yayıncı pubkey + manifest endpoint +
   aday parent listesi (k=8 hedefe karşı ~12 aday, over-provision).
2. İzleyici adaylara ICE bağlanır (hole punch; sınıflandırıcı symmetric/CGNAT derse TURN).
   En iyi k tanesini tutar; shard atamaları parent'lar arası AYRIK.
3. Shard çek → doğrula → yeniden inşa → küçük jitter buffer ile playout.

**Repair (5s→0s'i sağlayan mekanizma):**
- Parent'lar shard-canlılığı + heartbeat ile izlenir.
- Parent kaybında: FEC boşluğu **anında** kapatır (1 kayıp = 0 donma, ölçüldü). Bu sırada mesh
  yöneticisi yedek adaydan yeni parent terfi ettirir → 2. kayıptan önce k'yı geri yükle.
- **Anti-korelasyon**: parent'lar aynı üst-node'un altından seçilmez; bir üst arıza birden çok
  parent'ı düşürmesin (işaret ettiğimiz konsantrasyon riski). Coordinator çeşitliliği zorlar.

## 4. Supernode katmanı + teşvik (fiber-azınlık problemi)

- Peer upload headroom'unu ölçer; Tracker katmanlar: leaf (0–1 çocuk), relay (2–4), supernode (5+).
- Coordinator supernode'ları kaynağa yakın yerleştirir (sığ, yüksek-fanout çekirdek); leaf'ler kenarda.
- **Katkı-bilinçli QoS**: relay eden peer öncelikli parent slotu / düşük gecikme / yüksek kalite alır.
  Free-riding caydırılır. (Opsiyonel token/kredi — ürün kararı, §8.)
- Cold start ve supernode açığı edge enjeksiyonuyla kapatılır (hibrit).

## 5. Gecikme bütçesi — HEDEF ~1s (kilitli, motoru belirler)

~1s cam-cama, naif tasarımı 3. hop'ta patlatır. Onu mümkün kılan tek şey **cut-through
relaying**: relay shard'ı hash'leyip (BLAKE3, <1ms) **anında forward eder**, bloğu yeniden
birleştirmez, **yeniden buffer'lamaz**. Sadece izleyici tek bir playout/FEC buffer'ı tutar.

| Bileşen | Bütçe | Not |
|---|---|---|
| Capture + NVENC encode (LL, CBR, B-frame yok) | ~35ms | encoder buffer ≈ 1 kare |
| Paketleme + FEC encode (kaynak) | ~8ms | |
| Hop başına (cut-through) | ~25ms × derinlik | **sadece tek-yön ağ + hash**, buffer YOK |
| İzleyici jitter+FEC+playout buffer | ~150–250ms | **tek absorbe noktası — ayar düğmesi** |
| Decode + render | ~25ms | |

**Asıl bağlayıcı kısıt derinlik değil, biriken jitter.** Ortalama bütçe 25ms/hop'ta ~27 hop'a
izin verir; ama jitter hop başına birikir (varyans toplanır) ve izleyici buffer'ı *m shard'ın en
yavaşının* gelişini örtmeli. Pratikte: **derinliği ≤ ~5–6 tut** ki biriken jitter ~200ms buffer'a
sığsın. Bu da fanout'u sıkar → supernode/edge'e daha çok yaslanır → maliyet. ~1s'in bedeli bu.

**Buffer boyutları (motor için doğrudan sonuç):**
- İzleyici jitter/FEC buffer: **~200ms** (≈ 6 kare @30fps). Tek gerçek gecikme kaynağı.
- Relay forward buffer: **~0** (cut-through; sadece hash-doğrula-ilet).
- Parent seçimi RTT-farkını minimize etmeli (en yavaş-of-m kuyruğunu daraltır) → Coordinator kriteri.
- **LL profili k/m'i daraltır:** doğrulanmış k=8/m=6 dayanıklılık için iyi ama kuyruğu genişletir;
  ~1s için **k=6/m=4 (1.5x overhead)** ile başla, en-yavaş-of-m kuyruğunu ölçerek ayarla.
- Cut-through trust zamanlaması: manifest, shard'lardan biraz ÖNCE yüksek öncelikli yolda gider;
  uç doğrulama izleyicide (hash+imza) — kötü relay yalnız bant israf eder, sahte içerik geçemez.

## 6. Teknoloji yığını
- **Rust**: tokio, webrtc-rs/str0m, quinn (QUIC), reed-solomon-simd, ed25519-dalek, blake3.
- **Go**: nhooyr/websocket, Redis, pion/turn.
- **Edge**: coturn veya pion/turn + seeder; durumsuz.

## 7. İnşa sırası (MVP → ölçek)

**MVP-0 (tek bölge, hibrit-ağırlıklı) — spike'ı üretime çevir:**
- Go signaling/tracker (WebSocket + Redis).
- Rust peer motoru: webrtc-rs + RS(k,m) FEC + imzalı-manifest doğrulama + multi-parent çekim/repair.
- Yayıncı ingest: donanım H.264, tek kalite, blok+FEC+imza.
- 1 bölgesel edge = TURN (pion/turn) + cold-start seeder.
- Tarayıcı izleyici (WebRTC).
- **Hedef**: gerçek yayın, 1 yayıncı, N izleyici, mesh kurulur, peer öldür → donma yok (gerçek codec + gerçek ağ).

**MVP-1**: adaptif bitrate katmanları; parent çeşitliliği/anti-korelasyon; supernode katmanı;
coordinator peer-seçimi; NAT sınıflandırıcı → client telemetri (gerçek TURN oranı verisi).

**MVP-2**: çok-bölge edge (Anycast); QUIC native client; mesh optimizasyonu; moderasyon/abuse; analytics.

## 8. Kilitlenen ürün kararları + mühendislik sonuçları

1. **Kimlik = self-sovereign (hesapsız, key URL'de).**
   Kanal ID = yayıncının Ed25519 pubkey'i (kısa slug = base32(pubkey)). URL trust anchor'dır;
   izleyici key'i URL'den alır, chunk imzalarını doğrudan onunla doğrular. Identity servisi
   minimal: `kanalKey → {online?, bootstrap peer'lar}` (ileride DHT). Hesap/login/DB yok.
   *Sonuç:* key kaybı = kanal kaybı (cüzdan gibi); isim/avatar doğrulanmamış metadata; isim
   çakışması/phishing için ileride keşif-katmanı gerekir (MVP dışı).

2. **Gecikme = ultra-düşük ~1s.** → §5. Motoru belirleyen karar: **cut-through relaying**,
   kare-seviyesi blok, derinlik ≤ ~5–6, **izleyici-only ~200ms buffer**, NVENC LL config.

3. **Teşvik = saf QoS önceliği (token YOK).**
   Coordinator peer'ları ölçülen katkıya göre sıralar (relay edilen shard); yüksek katkı →
   kaynağa yakın supernode slotu + düşük gecikme + yüksek kalite. Free-rider reddedilmez
   (büyümeyi keser) ama daha derin/edge pozisyona itilir. *Sonuç:* katkı raporu MVP'de yumuşak/
   güvene dayalı (oynanabilir) → MVP-1'de imzalı makbuz (downstream "Y'den X aldım" imzalar) ile sertleştir.

4. **Codec = H.264 donanım (NVENC), AV1 yok.** → §1 encoder config. Kullanıcı donanımı
   RTX 3060 Mobile; NVENC ayrı ASIC → oyun + encode bir arada sorunsuz. Doğru karar.

5. **Moderasyon = yayıncı-lokal kara liste (merkezi denetim yok).**
   Her peer'ın (izleyici dahil) bir keypair'i olur → banlanabilirlik için. Ban = yayıncının
   **imzalı banlist'i** (manifest gibi); uyumlu supernode/parent banlı pubkey'e relay etmez.
   Sohbet ayrı DataChannel → imzalı sohbet-banlist ile kolay. *DÜRÜST UYARI:* lokal ban tacizi/
   sohbeti çözer ama **yasadışı içerik sorumluluğunu ÇÖZMEZ** — edge/TURN node'larından geçen
   içerik operatör sorumluluğu doğurabilir. Bu mimari değil **hukuk** sorunu; danışman şart.
