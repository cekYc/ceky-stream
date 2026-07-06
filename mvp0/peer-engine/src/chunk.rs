//! Chunk protokolu (ARCHITECTURE.md §2).
//!   Blok -> m DATA + (k-m) PARITY shard.
//!   Manifest: shard_hash[k] (BLAKE3) + meta; blok basina TEK Ed25519 imzasi (ucuz).
//!   Zero-trust: her hop forward'tan once hash(shard)==manifest.hash[idx] + imza dogrular.
use crate::crypto::{self, Identity};
use ed25519_dalek::{Signature, VerifyingKey};

pub type StreamId = [u8; 16];

/// Imzalanan kanonik meta. shard_hashes haric tum integrite buraya bagli.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub stream_id: StreamId,
    pub block_seq: u64,
    pub layer: u8,
    pub block_len: u32, // orijinal blok bayt uzunlugu (decode sonrasi truncate icin)
    pub ts_ms: u64,
    pub shard_hashes: Vec<[u8; 32]>, // k tane
}

impl Manifest {
    /// Deterministik kanonik serializasyon (imza girdisi).
    pub fn canonical(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(16 + 8 + 1 + 4 + 8 + 4 + self.shard_hashes.len() * 32);
        v.extend_from_slice(&self.stream_id);
        v.extend_from_slice(&self.block_seq.to_be_bytes());
        v.push(self.layer);
        v.extend_from_slice(&self.block_len.to_be_bytes());
        v.extend_from_slice(&self.ts_ms.to_be_bytes());
        v.extend_from_slice(&(self.shard_hashes.len() as u32).to_be_bytes());
        for h in &self.shard_hashes {
            v.extend_from_slice(h);
        }
        v
    }

    pub fn from_canonical(b: &[u8]) -> Option<Manifest> {
        if b.len() < 41 {
            return None;
        }
        let mut o = 0;
        let mut stream_id = [0u8; 16];
        stream_id.copy_from_slice(&b[o..o + 16]);
        o += 16;
        let block_seq = u64::from_be_bytes(b[o..o + 8].try_into().ok()?);
        o += 8;
        let layer = b[o];
        o += 1;
        let block_len = u32::from_be_bytes(b[o..o + 4].try_into().ok()?);
        o += 4;
        let ts_ms = u64::from_be_bytes(b[o..o + 8].try_into().ok()?);
        o += 8;
        let count = u32::from_be_bytes(b[o..o + 4].try_into().ok()?) as usize;
        o += 4;
        if b.len() < o + count * 32 {
            return None;
        }
        let mut shard_hashes = Vec::with_capacity(count);
        for _ in 0..count {
            let mut h = [0u8; 32];
            h.copy_from_slice(&b[o..o + 32]);
            o += 32;
            shard_hashes.push(h);
        }
        Some(Manifest { stream_id, block_seq, layer, block_len, ts_ms, shard_hashes })
    }
}

/// Imzali manifest. Tel formati: [sig 64][canonical...].
#[derive(Clone)]
pub struct SignedManifest {
    pub manifest: Manifest,
    pub canonical: Vec<u8>,
    pub sig: Signature,
}

impl SignedManifest {
    pub fn create(id: &Identity, manifest: Manifest) -> Self {
        let canonical = manifest.canonical();
        let sig = id.sign(&canonical);
        SignedManifest { manifest, canonical, sig }
    }
    pub fn to_wire(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(64 + self.canonical.len());
        v.extend_from_slice(&self.sig.to_bytes());
        v.extend_from_slice(&self.canonical);
        v
    }
    pub fn from_wire(b: &[u8]) -> Option<SignedManifest> {
        if b.len() < 64 {
            return None;
        }
        let sig = Signature::from_bytes(b[..64].try_into().ok()?);
        let canonical = b[64..].to_vec();
        let manifest = Manifest::from_canonical(&canonical)?;
        Some(SignedManifest { manifest, canonical, sig })
    }
    pub fn verify(&self, pk: &VerifyingKey) -> bool {
        crypto::verify(pk, &self.canonical, &self.sig)
    }
}

/// Tek bir kodlanmis shard. Tel: [stream 16][seq 8][layer 1][idx 1][flags 1][len 4][payload].
#[derive(Clone, Debug, PartialEq)]
pub struct Shard {
    pub stream_id: StreamId,
    pub block_seq: u64,
    pub layer: u8,
    pub idx: u8,
    pub is_parity: bool,
    pub payload: Vec<u8>,
}

impl Shard {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(31 + self.payload.len());
        v.extend_from_slice(&self.stream_id);
        v.extend_from_slice(&self.block_seq.to_be_bytes());
        v.push(self.layer);
        v.push(self.idx);
        v.push(if self.is_parity { 1 } else { 0 });
        v.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        v.extend_from_slice(&self.payload);
        v
    }
    pub fn decode(b: &[u8]) -> Option<Shard> {
        if b.len() < 31 {
            return None;
        }
        let mut stream_id = [0u8; 16];
        stream_id.copy_from_slice(&b[0..16]);
        let block_seq = u64::from_be_bytes(b[16..24].try_into().ok()?);
        let layer = b[24];
        let idx = b[25];
        let is_parity = b[26] == 1;
        let len = u32::from_be_bytes(b[27..31].try_into().ok()?) as usize;
        if b.len() < 31 + len {
            return None;
        }
        Some(Shard { stream_id, block_seq, layer, idx, is_parity, payload: b[31..31 + len].to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest(k: usize) -> Manifest {
        Manifest {
            stream_id: [7; 16],
            block_seq: 42,
            layer: 0,
            block_len: 100,
            ts_ms: 123456,
            shard_hashes: (0..k).map(|i| crypto::hash(&[i as u8; 8])).collect(),
        }
    }

    #[test]
    fn manifest_canonical_roundtrip() {
        let m = sample_manifest(6);
        let parsed = Manifest::from_canonical(&m.canonical()).unwrap();
        assert_eq!(m, parsed);
    }

    #[test]
    fn signed_manifest_wire_and_verify() {
        let id = Identity::generate();
        let sm = SignedManifest::create(&id, sample_manifest(6));
        let wire = sm.to_wire();
        let got = SignedManifest::from_wire(&wire).unwrap();
        assert!(got.verify(&id.public()));
        assert_eq!(got.manifest, sm.manifest);
    }

    #[test]
    fn forged_manifest_rejected() {
        let real = Identity::generate();
        let attacker = Identity::generate();
        // saldirgan kendi imzasiyla manifest uretir, izleyici gercek pubkey ile dogrular
        let sm = SignedManifest::create(&attacker, sample_manifest(6));
        assert!(!sm.verify(&real.public()));
    }

    #[test]
    fn shard_wire_roundtrip() {
        let s = Shard {
            stream_id: [1; 16],
            block_seq: 9,
            layer: 0,
            idx: 3,
            is_parity: true,
            payload: vec![5, 6, 7, 8, 9],
        };
        assert_eq!(Shard::decode(&s.encode()).unwrap(), s);
    }
}
