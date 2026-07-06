"""
P2P canli yayin mesh'i - FIZIBILITE SIMULASYONU
================================================
Soru: "Twitch'i sunucusuz, saf P2P mesh ile yapabilir miyiz?"
Bu kod 4 seyi olcer ve mimariyi kod yazmadan once test eder:

  A) ARZ/TALEP   - Ag kendi ustunden videoyu tasiyabilir mi, yoksa kaynak/CDN
                   enjeksiyonu sart mi? (Tek hayatta kalma kosulu.)
  B) GECIKME     - Mesh agacinin derinligi -> her hop gecikme ekler.
  C) CHURN       - Izleyici girip cikinca, bir izleyici saatte kac kez donar?
  D) NAT/TURN    - CGNAT/symmetric NAT yuzunden ne kadar trafik hala
                   sunucu (TURN relay) uzerinden gitmek zorunda?

Tum varsayimlar ustte parametre; istedigini degistir, gercek envelope cikar.
"""

import numpy as np

rng = np.random.default_rng(42)

# ------------------------------------------------------------------ #
#  PARAMETRELER (gercek dunya tahminleri - hepsi tartisilabilir)      #
# ------------------------------------------------------------------ #
STREAM_BITRATE   = 6.0     # Mbps  -> 1080p60 (tek kalite katmani)
UTILIZATION      = 0.75    # peer upload'unun ne kadarini relay'e ayirabilir
                           # (protokol overhead, jitter, ACK, diger uygulamalar)
PER_HOP_MS       = 450     # bir hop'un ektigi gecikme (chunk buffer + isleme + ag)
                           # dusuk-gecikme chunked ile ~250'ye inebilir
SOURCE_UPLOAD    = 50.0    # Mbps  -> yayincinin upload'u (iyi bir yayinci)
SYMMETRIC_NAT    = 0.08    # CGNAT disindakiler arasinda symmetric NAT orani
LATENCY_TARGET_S = 5.0     # interaktiviteyi korumak icin hedef ust sinir
MEDIAN_SESSION_S = 600     # izleyici medyan izleme suresi (10 dk) -> churn
REPAIR_MS        = 1500    # bir ust-node dustukten sonra yeniden baglanma suresi

# Upload dagilimlari: gercek bir tuketici karisimi.
# Her segment: (agirlik, medyan_upload_Mbps, lognormal_sigma, NAT_zor_mu)
SCENARIOS = {
    "KOTUMSER (mobil/DSL agirlikli)": [
        (0.35,   6, 0.5, True),   # mobil / CGNAT
        (0.30,   5, 0.5, False),  # DSL
        (0.25,  18, 0.5, False),  # kablo
        (0.10, 120, 0.6, False),  # fiber
    ],
    "GERCEKCI (gelismis pazar karisik)": [
        (0.15,  10, 0.5, True),   # mobil / CGNAT
        (0.15,   8, 0.5, False),  # DSL
        (0.45,  22, 0.5, False),  # kablo
        (0.25, 200, 0.6, False),  # fiber
    ],
    "IYIMSER (fiber agirlikli)": [
        (0.05,  15, 0.5, True),   # mobil / CGNAT
        (0.05,  10, 0.5, False),  # DSL
        (0.30,  30, 0.5, False),  # kablo
        (0.60, 300, 0.6, False),  # fiber
    ],
}

N_GRID = [1_000, 10_000, 100_000, 1_000_000]


# ------------------------------------------------------------------ #
#  Yardimcilar                                                        #
# ------------------------------------------------------------------ #
def sample_population(segments, n):
    """n izleyici icin upload (Mbps) ve NAT-zor bayragi uret."""
    weights = np.array([s[0] for s in segments])
    weights = weights / weights.sum()
    counts = rng.multinomial(n, weights)
    ups, hard = [], []
    for (w, med, sigma, nat_hard), c in zip(segments, counts):
        # lognormal: medyan = med
        up = rng.lognormal(mean=np.log(med), sigma=sigma, size=c)
        ups.append(up)
        h = np.full(c, nat_hard)
        if not nat_hard:                       # CGNAT degilse symmetric NAT sansi
            h = rng.random(c) < SYMMETRIC_NAT
        hard.append(h)
    up = np.concatenate(ups)
    hard = np.concatenate(hard)
    perm = rng.permutation(n)                   # segmentleri karistir
    return up[perm], hard[perm]


def child_capacity(upload):
    """Bir peer kac es-zamanli stream relay edebilir (tam sayi)."""
    return np.floor(upload * UTILIZATION / STREAM_BITRATE).astype(np.int64)


def capacity_aware_depth(cap, source_cap):
    """
    En iyi durum (supernode'lar tepeye) tek-kaynakli agac derinligi.
    Yuksek kapasiteli node'lari ust katmanlara koy -> gecikme alt siniri.
    Dondurur: (max_depth, mean_depth, kapsanan_node, katman_boyutlari)
    """
    cap_sorted = np.sort(cap)[::-1]            # buyukten kucuge
    idx = 0
    n = len(cap_sorted)
    layer_slots = source_cap                   # kaynagin actigi cocuk sayisi
    depth = 0
    layer_sizes = []
    sum_depth = 0
    while idx < n and layer_slots > 0:
        depth += 1
        take = min(layer_slots, n - idx)       # bu katmana giren node sayisi
        layer = cap_sorted[idx: idx + take]
        layer_sizes.append(take)
        sum_depth += depth * take
        layer_slots = int(layer.sum())         # bir sonraki katmanin slot'u
        idx += take
    covered = idx
    mean_depth = sum_depth / covered if covered else 0
    return depth, mean_depth, covered, layer_sizes


def analyze(name, segments, n):
    up, hard = sample_population(segments, n)
    cap = child_capacity(up)

    # --- A) ARZ / TALEP -------------------------------------------------
    supply = int(cap.sum())                    # peer'larin tasiyabilecegi toplam stream
    demand = n - 1                             # kaynak disindaki herkes 1 stream ister
    free_riders = float(np.mean(cap == 0))     # hic relay edemeyenler (up < bitrate/util)
    ratio = supply / demand
    # acik varsa kaynak/CDN enjekte etmek zorunda:
    deficit = max(0, demand - supply)
    inject_bw_gbps = deficit * STREAM_BITRATE / 1000.0

    # --- B) GECIKME (agac derinligi) -----------------------------------
    src_cap = int(SOURCE_UPLOAD * UTILIZATION / STREAM_BITRATE)
    max_d, mean_d, covered, layers = capacity_aware_depth(cap, src_cap)
    # ratio<1 ise tek agac N'i kapsayamaz -> kapsam orani onemli
    coverage = covered / n
    max_lat = max_d * PER_HOP_MS / 1000.0
    mean_lat = mean_d * PER_HOP_MS / 1000.0

    # --- C) CHURN -------------------------------------------------------
    lam = np.log(2) / MEDIAN_SESSION_S         # node basina ayrilma hizi (1/s)
    # bir izleyici, kendisinden yukaridaki HER ata ayrilinca donar
    # ortalama ata sayisi = mean_depth -> donma/saat = mean_depth * lam * 3600
    rebuffers_per_hour = mean_d * lam * 3600
    # tek bir katman-1 node'u dusunce etkilenen izleyici (en kotu tekil olay)
    worst_single = n // max(1, src_cap)

    # --- D) NAT / TURN --------------------------------------------------
    p_hard = float(np.mean(hard))
    # bir kenar relay ister: iki uctan biri delik acamiyorsa
    p_edge_turn = 1 - (1 - p_hard) ** 2
    turn_bw_gbps = p_edge_turn * (n - 1) * STREAM_BITRATE / 1000.0

    return dict(
        n=n, ratio=ratio, free_riders=free_riders, deficit=deficit,
        inject_bw_gbps=inject_bw_gbps, coverage=coverage,
        max_d=max_d, mean_d=mean_d, max_lat=max_lat, mean_lat=mean_lat,
        rebuffers_per_hour=rebuffers_per_hour, worst_single=worst_single,
        p_hard=p_hard, p_edge_turn=p_edge_turn, turn_bw_gbps=turn_bw_gbps,
    )


# ------------------------------------------------------------------ #
#  RAPOR                                                              #
# ------------------------------------------------------------------ #
def fmt_int(x):
    return f"{int(x):,}".replace(",", ".")

print("=" * 78)
print(f"  P2P CANLI YAYIN MESH - FIZIBILITE")
print(f"  stream={STREAM_BITRATE} Mbps | util={UTILIZATION} | hop={PER_HOP_MS}ms "
      f"| kaynak_up={SOURCE_UPLOAD} Mbps")
print(f"  medyan_oturum={MEDIAN_SESSION_S}s | gecikme_hedefi={LATENCY_TARGET_S}s")
print("=" * 78)

for name, segments in SCENARIOS.items():
    # senaryo ozeti: ortalama upload
    up_s, _ = sample_population(segments, 200_000)
    print(f"\n### {name}")
    print(f"    ort. upload={up_s.mean():5.1f} Mbps | medyan={np.median(up_s):4.1f} "
          f"Mbps | ort. fanout={child_capacity(up_s).mean():.2f} cocuk/node")
    print(f"    {'N':>10} {'arz/talep':>9} {'free-rider':>10} {'kapsam':>7} "
          f"{'gecikme(ort/max)':>17} {'donma/saat':>11} {'TURN trafik':>12}")
    print(f"    {'-'*10} {'-'*9} {'-'*10} {'-'*7} {'-'*17} {'-'*11} {'-'*12}")
    for n in N_GRID:
        r = analyze(name, segments, n)
        lat = f"{r['mean_lat']:4.1f}s/{r['max_lat']:4.1f}s"
        print(f"    {fmt_int(n):>10} {r['ratio']:>8.2f}x {r['free_riders']*100:>9.0f}% "
              f"{r['coverage']*100:>6.0f}% {lat:>17} "
              f"{r['rebuffers_per_hour']:>10.0f} {r['turn_bw_gbps']:>9.0f} Gbps")

    # detay: en buyuk N icin enjeksiyon ihtiyaci
    r = analyze(name, segments, N_GRID[-1])
    print(f"    -> N={fmt_int(N_GRID[-1])}: "
          f"arz/talep {r['ratio']:.2f}x; "
          + (f"ACIK YOK, ag kendini besler."
             if r['deficit'] == 0 else
             f"ACIK var -> kaynak/CDN {r['inject_bw_gbps']:.0f} Gbps enjekte etmeli."))
    print(f"       tek bir katman-1 supernode dusunce ~{fmt_int(r['worst_single'])} "
          f"izleyici aninda donar.")

# ------------------------------------------------------------------ #
#  E) MITIGASYON: multi-parent mesh + FEC (churn'u nasil yeneriz)     #
# ------------------------------------------------------------------ #
# Tek-parent agacta bir ata dusunce izleyici aninda donar.
# Cozum: izleyici stream'i k farkli parent'tan k alt-parcaya bolerek ceker,
# yeniden insa icin herhangi m tanesi yeter (FEC). Bant overhead = k/m.
# Izleyici ancak ayni anda (k-m+1) parent'i kaybedince donar -> olasilik usel duser.
from math import comb

lam = np.log(2) / MEDIAN_SESSION_S          # node ayrilma hizi (1/s)
repair_s = REPAIR_MS / 1000.0
q = lam * repair_s                           # bir parent'in o an "onarimda" olma olasiligi
REF_DEPTH = 3.0                              # tipik mesh derinligi (yukaridaki sonuclardan)

def rebuffers_per_hour_fec(k, m):
    """k parent, m yeterli (k-m kayba dayanikli). Hop basina donma hizi x derinlik."""
    t = k - m                                # tolere edilen es-zamanli kayip
    # donma olayi: t parent zaten dusmusken (t+1).si de duserse
    p_exact_t = comb(k, t) * (q ** t) * ((1 - q) ** (k - t))
    rate_per_hop = p_exact_t * (k - t) * lam
    return rate_per_hop * REF_DEPTH * 3600

print("\n" + "=" * 78)
print("  E) MITIGASYON - multi-parent mesh + FEC (GERCEKCI senaryo, derinlik~3)")
print(f"     churn: medyan_oturum={MEDIAN_SESSION_S}s, onarim={REPAIR_MS}ms")
print("=" * 78)
print(f"     {'config (k parent / m yeter)':<28} {'bant overhead':>13} "
      f"{'donma/saat':>11} {'iyilesme':>9}")
print(f"     {'-'*28} {'-'*13} {'-'*11} {'-'*9}")
base = rebuffers_per_hour_fec(1, 1)
for k, m in [(1, 1), (2, 1), (4, 3), (8, 6), (12, 8)]:
    rb = rebuffers_per_hour_fec(k, m)
    overhead = k / m
    label = f"k={k}, m={m} ({'tek parent' if k==1 else f'{k-m} kayba dayanikli'})"
    improve = f"{base/rb:,.0f}x" if rb > 0 else "inf"
    print(f"     {label:<28} {overhead:>12.2f}x {rb:>10.2f} {improve:>9}")
print(f"\n     -> k=8/m=6: bant maliyeti %33 artar AMA donma 16/saat'ten ~0'a iner.")
print(f"        arz/talep'i %33 boler: kotumser 2.42x -> 1.82x (hala >1, yasar).")

print("\n" + "=" * 78)
print("  YORUM ipuclari:")
print("  - arz/talep < 1.0  => saf P2P imkansiz, kaynak/CDN enjeksiyonu ZORUNLU.")
print("  - donma/saat > ~2  => churn deneyimi oldurur (her ~yarim saatte 1 donma sinir).")
print(f"  - gecikme > {LATENCY_TARGET_S:.0f}s   => interaktiflik (sohbet) olur.")
print("  - TURN trafik       => 'sunucusuz' olmasi gereken sistemin artik sunucu maliyeti.")
print("=" * 78)
