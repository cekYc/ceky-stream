# MVP-0 Protokolleri

İki ayrı düzlem, iki ayrı format. **Kontrol JSON, veri binary.**

## 1. Kontrol düzlemi — Tracker ⇄ Peer (satır-sınırlı JSON)

Taşıma: MVP-0'da TCP + `\n`-sınırlı JSON (browser için WebSocket adaptörü = MVP-1).
Tracker yalnız eşleştirir; **medya buradan geçmez**.

### Peer → Tracker
| type | alanlar | anlam |
|---|---|---|
| `hello` | `role, channel, peerId, nat, upTier` | swarm'a katıl (peerId = kendi pubkey'in) |
| `publish` | `channel, peerId, ...` | yayıncı kanalı açar |
| `watch` | `channel` | aday parent listesi iste |
| `signal` | `to, data` | ICE/SDP el sıkışmasını `to` peer'a ilet |
| `stats` | `servedShards` | yumuşak katkı raporu (QoS) |
| `bye` | — | ayrıl |

### Tracker → Peer
| type | alanlar | anlam |
|---|---|---|
| `welcome` | `selfId, stun[], turn[]` | kayıt onayı + STUN/TURN |
| `parents` | `channel, candidates[]` | ~12 aday parent (k=6–8'e karşı over-provision) |
| `signal` | `from, data` | relay'lenen el sıkışma |
| `peer-left` | `peerId` | bir üye ayrıldı |
| `error` | `error` | — |

`candidate = { peerId, nat, upTier, hint }`. Sıralama: broadcaster > supernode > relay > leaf,
eşitlikte yüksek `servedShards` önce (saf QoS teşviki).

## 2. Veri düzlemi — Shard & Manifest (binary, big-endian)

### Manifest (kanonik, imzalanan baytlar)
```
[stream_id 16][block_seq u64][layer u8][block_len u32][ts_ms u64][count u32][shard_hash[count] 32B...]
```
- `shard_hash` = BLAKE3(shard). `count` = k.
- **İmza:** Ed25519(yayıncı_priv, kanonik). Tel: `[sig 64][kanonik...]`.
- Blok başına **tek** imza (per-paket değil → ucuz, cut-through'a uygun).

### Shard (tel)
```
[stream_id 16][block_seq u64][layer u8][idx u8][flags u8][payload_len u32][payload...]
```
- `flags` bit0 = parity. `idx` ∈ [0,k).

### Zero-trust doğrulama (her hop / izleyici)
1. `BLAKE3(shard) == manifest.shard_hash[idx]` değilse → shard düşür.
2. Manifest imzası yayıncı pubkey ile tutmuyorsa → blok reddet.
3. İzleyici ≥ m geçerli shard ile RS(k,m) yeniden inşa eder, sonra yeniden-inşa edilen
   veri shard'larının hash'ini de manifest'e karşı doğrular.

Sonuç: kötü niyetli peer ne sahte shard (hash tutmaz) ne sahte manifest (imza tutmaz) sokabilir.
