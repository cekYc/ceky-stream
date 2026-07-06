# Adım 1 — Fizibilite Kararı (P2P Canlı Yayın Mesh)

> Kaynak: `p2p_feasibility.py` (çalıştırılabilir simülasyon). Tüm varsayımlar dosyanın
> başındaki parametrelerde; değiştirip kendi envelope'unu çıkarabilirsin.

## Özet karar

**Saf P2P teorik olarak yaşar, ama "sunucusuz" değil — hibrit + redundans zorunlu.**
Simülasyon kendi önceki iki iddiamı çürüttü ve gerçek iki katili ortaya çıkardı.

## Bulgular (3 senaryo × N=1K→1M)

| Boyut | Sonuç | Karar |
|---|---|---|
| **A — Arz/talep** | Kötümserde bile **2.4x**, gerçekçi 8.8x, iyimser 28x | ✅ Ağ kendini besler. "Upload asimetrisi çökertir" iddiam **toplamda yanlıştı** — fiber azınlık free-rider'ları taşıyor. |
| **B — Gecikme** | En iyi durum ağacı **1–2 s** | ✅ Birincil katil değil. (Ama bu *taban*; gerçek yerleşim daha derin.) |
| **C — Churn** | Tek-parent ağaçta **~12 donma/saat** (her ~5 dk) | ❌ **KATİL #1.** Deneyimi öldürür. |
| **D — NAT/TURN** | Trafiğin ~%64'ü relay → N=1M'de **1.4–3.9 Tbps** | ❌ **KATİL #2.** "Sunucusuz" sistemin sunucu faturası. |
| **+ Konsantrasyon** | Tek bir katman-1 supernode düşünce **~166K izleyici** anında donar | ❌ Sığ ağacın bedeli: tekil arıza yarıçapı felaket. |

## Kritik içgörü

İyi gecikmeyi veren şey (supernode'ları tepeye koyan sığ ağaç) **aynı anda** churn
ve konsantrasyon riskini büyütüyor. Gecikme ↔ dayanıklılık doğrudan çatışıyor.

## Mitigasyon (ölçülmüş çözüm)

**Multi-parent mesh + FEC** — izleyici stream'i `k` parent'tan çekiyor, yeniden
inşa için `m` yetiyor:

| Config | Bant overhead | Donma/saat | İyileşme |
|---|---|---|---|
| k=1 (tek parent) | 1.00x | 12.5 | — |
| **k=8, m=6** | **1.33x** | **0.01** | **2000x** |
| k=12, m=8 | 1.50x | ~0 | 28M x |

→ **k=8/m=6 öneriliyor.** %33 bant maliyetiyle churn'ü çözüyor; arz/talep'i %33
bölse de kötümser 2.42x→1.82x, hâlâ >1.

## Adım 2 için revize edilmiş kısıtlar (prototip bunları varsaymalı)

1. **Tek ağaç DEĞİL** — multi-parent mesh (k≈8) + FEC/MDC (m≈6). Tasarımın "ilk
   5–10 izleyiciye yolla" kısmı tek-parent ima ediyordu; onu değiştir.
2. **TURN/edge relay gün 1'den planla** — saf hole-punching trafiğin ~%36'sını
   bırakır. Bölgesel relay node'ları hem TURN hem CDN-fallback görevi görsün → hibrit.
3. **Supernode'u aşırı promote etme** — gecikme uğruna 6-fanout'lu sığ ağaç tekil
   arıza yarıçapını 166K'ya çıkarıyor. Fanout'u sınırla, derinliği kabul et.
4. **Free-rider gerçeği** — kötümser pazarda yükün yarısı fiber azınlıkta; teşvik/
   öncelik mekanizması (relay edene düşük gecikme) gerekebilir.

## Sonraki adım

Adım 2 = **minimal 2-hop relay spike**, ama yukarıdaki kısıtlarla: 1 yayıncı →
N parent → 1 izleyici, FEC'li multi-parent çekim, bir parent düşünce donma ölçümü.
Önce Rust (native, max kontrol) mı yoksa WebRTC (browser erişimi) mı — bu karar
prototipin dilini belirler.
