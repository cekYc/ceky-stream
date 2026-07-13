//! Izleyici tarafi yeniden-insa + playout buffer (ARCHITECTURE.md §5).
//! Zero-trust sinirinin uygulandigi yer: her shard hash'i manifest'e karsi dogrulanir,
//! manifest imzasi yayinci pubkey'ine karsi dogrulanir. Sahte shard hash tutmaz ->
//! dusurulur; sahte manifest imza tutmaz -> blok hic kabul edilmez.
//!
//! NOT: ~200ms (~6 kare) playout gecikmesi gercek zamanli ag icindir; bu senkron
//! cekirdek dogrulugu kanitlar (sureklilik), zamanlama §5'te bütçelenir.
use crate::chunk::{Shard, SignedManifest};
use crate::crypto;
use crate::fec::Fec;
use ed25519_dalek::VerifyingKey;
use std::collections::HashMap;

struct BlockState {
    manifest: Option<SignedManifest>,
    shards: Vec<Option<Vec<u8>>>,
    done: bool,
}

pub struct ViewerAssembler {
    fec: Fec,
    pubkey: VerifyingKey,
    blocks: HashMap<u64, BlockState>,
    pub recovered: u64,
    pub verify_fail: u64,
    pub min_seq: u64, // kurtarilan en kucuk block_seq (sureklilik olcumu icin)
    pub max_seq: u64, // kurtarilan en buyuk block_seq
    store_output: bool, // opt-in: kurtarilan blok baytlarini sakla (ingest/dosya kurma)
    output: HashMap<u64, Vec<u8>>,
}

impl ViewerAssembler {
    pub fn new(fec: Fec, pubkey: VerifyingKey) -> Self {
        ViewerAssembler {
            fec,
            pubkey,
            blocks: HashMap::new(),
            recovered: 0,
            verify_fail: 0,
            min_seq: u64::MAX,
            max_seq: 0,
            store_output: false,
            output: HashMap::new(),
        }
    }

    /// Kurtarilan blok baytlarini saklamayi ac (ingest: dosyayi yeniden kurmak icin).
    /// Canli yayinda kapali kalmali (bellek); sadece dosya/ingest senaryosunda.
    pub fn keep_output(&mut self) {
        self.store_output = true;
    }

    /// Kurtarilan bloklari (block_seq -> bayt) al ve icerideki tamponu bosalt.
    pub fn take_output(&mut self) -> HashMap<u64, Vec<u8>> {
        std::mem::take(&mut self.output)
    }

    fn slot(&mut self, seq: u64, k: usize) -> &mut BlockState {
        self.blocks
            .entry(seq)
            .or_insert_with(|| BlockState { manifest: None, shards: vec![None; k], done: false })
    }

    pub fn on_manifest(&mut self, sm: SignedManifest) {
        if !sm.verify(&self.pubkey) {
            return; // zero-trust: sahte/imzasiz manifest reddedilir
        }
        let seq = sm.manifest.block_seq;
        let k = sm.manifest.shard_hashes.len();
        {
            let st = self.slot(seq, k);
            st.manifest = Some(sm);
        }
        self.try_decode(seq);
    }

    pub fn on_shard(&mut self, shard: Shard) {
        let seq = shard.block_seq;
        let idx = shard.idx as usize;
        // k'yi manifest'ten ogrenmeden once gecici slot k=idx+1 buyuyebilir; manifest
        // gelince zaten dogru k ile yeniden ayarlanir. Basit tutmak icin idx tabanli.
        let k_hint = idx + 1;
        {
            let st = self.slot(seq, k_hint);
            if idx >= st.shards.len() {
                st.shards.resize(idx + 1, None);
            }
            st.shards[idx] = Some(shard.payload);
        }
        self.try_decode(seq);
    }

    fn try_decode(&mut self, seq: u64) {
        // manifest + yeterli shard var mi?
        let (hashes, block_len) = {
            let st = match self.blocks.get(&seq) {
                Some(s) if !s.done => s,
                _ => return,
            };
            match &st.manifest {
                Some(sm) => (sm.manifest.shard_hashes.clone(), sm.manifest.block_len as usize),
                None => return,
            }
        };

        // zero-trust: her mevcut shard'i hash'e gore dogrula, tutmayani dusur
        let snapshot = {
            let st = self.blocks.get_mut(&seq).unwrap();
            if st.shards.len() < hashes.len() {
                st.shards.resize(hashes.len(), None);
            }
            for i in 0..hashes.len() {
                if let Some(p) = &st.shards[i] {
                    if crypto::hash(p) != hashes[i] {
                        st.shards[i] = None; // sahte shard
                    }
                }
            }
            st.shards.clone()
        };

        if snapshot.iter().filter(|s| s.is_some()).count() < self.fec.data {
            return;
        }

        if let Some(block) = self.fec.decode_block(snapshot, block_len) {
            // butunluk: yeniden-insa edilen veri shard'larinin hash'i de tutmali
            let re = self.fec.encode_block(&block);
            let good = (0..self.fec.data).all(|i| crypto::hash(&re[i]) == hashes[i]);
            let st = self.blocks.get_mut(&seq).unwrap();
            st.done = true;
            if good {
                self.recovered += 1;
                self.min_seq = self.min_seq.min(seq);
                self.max_seq = self.max_seq.max(seq);
                if self.store_output {
                    self.output.insert(seq, block);
                }
            } else {
                self.verify_fail += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Manifest, SignedManifest, Shard};
    use crate::crypto::Identity;

    fn produce(id: &Identity, fec: &Fec, seq: u64, block: &[u8]) -> (SignedManifest, Vec<Shard>) {
        let shards = fec.encode_block(block);
        let hashes = shards.iter().map(|s| crypto::hash(s)).collect();
        let m = Manifest {
            stream_id: [7; 16],
            block_seq: seq,
            layer: 0,
            block_len: block.len() as u32,
            ts_ms: 0,
            shard_hashes: hashes,
        };
        let sm = SignedManifest::create(id, m);
        let sh = shards
            .into_iter()
            .enumerate()
            .map(|(i, p)| Shard {
                stream_id: [7; 16],
                block_seq: seq,
                layer: 0,
                idx: i as u8,
                is_parity: i >= fec.data,
                payload: p,
            })
            .collect();
        (sm, sh)
    }

    #[test]
    fn recovers_with_one_missing_parent() {
        let id = Identity::generate();
        let mut va = ViewerAssembler::new(Fec::new(4, 2), id.public());
        let block = vec![9u8; 100];
        let (sm, shards) = produce(&id, &Fec::new(4, 2), 0, &block);
        va.on_manifest(sm);
        for s in shards.into_iter().take(5) {
            // 1 parent kayip (6'dan 5 shard) -> yine de insa eder
            va.on_shard(s);
        }
        assert_eq!(va.recovered, 1);
        assert_eq!(va.verify_fail, 0);
    }

    #[test]
    fn drops_tampered_shard_but_still_recovers() {
        let id = Identity::generate();
        let mut va = ViewerAssembler::new(Fec::new(4, 2), id.public());
        let block = vec![5u8; 100];
        let (sm, mut shards) = produce(&id, &Fec::new(4, 2), 0, &block);
        va.on_manifest(sm);
        shards[0].payload[0] ^= 0xff; // kotu niyetli peer sahte shard sokar
        for s in shards {
            va.on_shard(s);
        }
        // sahte shard hash tutmaz -> dusurulur; kalan 5 shard ile temiz insa
        assert_eq!(va.recovered, 1);
        assert_eq!(va.verify_fail, 0);
    }

    #[test]
    fn freezes_when_too_few_shards() {
        let id = Identity::generate();
        let mut va = ViewerAssembler::new(Fec::new(4, 2), id.public());
        let block = vec![1u8; 100];
        let (sm, shards) = produce(&id, &Fec::new(4, 2), 0, &block);
        va.on_manifest(sm);
        for s in shards.into_iter().take(3) {
            // sadece 3 shard (< m=4) -> kurtarilamaz
            va.on_shard(s);
        }
        assert_eq!(va.recovered, 0); // donma
    }
}
