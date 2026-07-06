//! Forward Error Correction — Reed-Solomon(data, parity).
//! Spike'taki tek-parite XOR'un uretim hali: herhangi `data` shard ile blok geri gelir.
//! parity=0 -> FEC yok (tek-parent kolu icin; tek shard = blok).
use reed_solomon_erasure::galois_8::ReedSolomon;

pub struct Fec {
    pub data: usize,
    pub parity: usize,
    rs: Option<ReedSolomon>,
}

impl Fec {
    pub fn new(data: usize, parity: usize) -> Self {
        let rs = if parity == 0 {
            None
        } else {
            Some(ReedSolomon::new(data, parity).expect("gecersiz RS parametreleri"))
        };
        Fec { data, parity, rs }
    }

    pub fn k(&self) -> usize {
        self.data + self.parity
    }

    /// Blok -> k esit-boy shard (ilk `data` veri, son `parity` parite).
    pub fn encode_block(&self, block: &[u8]) -> Vec<Vec<u8>> {
        let shard_len = ((block.len() + self.data - 1) / self.data).max(1);
        let mut shards: Vec<Vec<u8>> = Vec::with_capacity(self.k());
        for i in 0..self.data {
            let start = i * shard_len;
            let mut s = vec![0u8; shard_len];
            if start < block.len() {
                let end = (start + shard_len).min(block.len());
                s[..end - start].copy_from_slice(&block[start..end]);
            }
            shards.push(s);
        }
        for _ in 0..self.parity {
            shards.push(vec![0u8; shard_len]);
        }
        if let Some(rs) = &self.rs {
            rs.encode(&mut shards).expect("encode");
        }
        shards
    }

    /// Herhangi >= `data` shard ile yeniden insa; orijinal bayta truncate.
    pub fn decode_block(&self, mut shards: Vec<Option<Vec<u8>>>, block_len: usize) -> Option<Vec<u8>> {
        let present = shards.iter().filter(|s| s.is_some()).count();
        if present < self.data {
            return None; // m'den az shard -> kurtarilamaz (donma)
        }
        match &self.rs {
            Some(rs) => rs.reconstruct(&mut shards).ok()?,
            None => {} // parity yok: shard0 zaten veri
        }
        let mut out = Vec::with_capacity(block_len);
        for i in 0..self.data {
            out.extend_from_slice(shards[i].as_ref()?);
        }
        out.truncate(block_len);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 31 + 7) as u8).collect()
    }

    #[test]
    fn roundtrip_no_loss() {
        let fec = Fec::new(4, 2);
        let b = block(100);
        let shards = fec.encode_block(&b);
        let opt: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
        assert_eq!(fec.decode_block(opt, b.len()).unwrap(), b);
    }

    #[test]
    fn recover_one_and_two_erasures() {
        let fec = Fec::new(4, 2); // 2 kayba dayanikli
        let b = block(100);
        let shards = fec.encode_block(&b);
        for drops in [vec![0], vec![1, 4], vec![2, 5]] {
            let mut opt: Vec<Option<Vec<u8>>> = shards.iter().cloned().map(Some).collect();
            for d in &drops {
                opt[*d] = None;
            }
            assert_eq!(fec.decode_block(opt, b.len()).unwrap(), b, "drops={:?}", drops);
        }
    }

    #[test]
    fn three_erasures_unrecoverable() {
        let fec = Fec::new(4, 2);
        let b = block(100);
        let shards = fec.encode_block(&b);
        let mut opt: Vec<Option<Vec<u8>>> = shards.into_iter().map(Some).collect();
        opt[0] = None;
        opt[1] = None;
        opt[2] = None; // 3 kayip > parity -> None
        assert!(fec.decode_block(opt, b.len()).is_none());
    }

    #[test]
    fn deterministic_encode() {
        let fec = Fec::new(4, 2);
        let b = block(80);
        assert_eq!(fec.encode_block(&b), fec.encode_block(&b)); // dogrulama icin sart
    }
}
