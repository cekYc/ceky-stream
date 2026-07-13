//! P2P canli yayin peer motoru cekirdegi (MVP-0).
//!
//! Modul sinirlari = ARCHITECTURE.md veri duzlemi bilesenleri:
//!   - crypto    : Ed25519 kimlik + imza, BLAKE3 hash, kanal slug (self-sovereign)
//!   - chunk     : Manifest (blok basina 1 imza) + Shard tel formati (zero-trust)
//!   - fec       : Reed-Solomon(k,m) encode/decode (spike'taki XOR'un uretim hali)
//!   - transport : Transport trait + in-process Loopback (webrtc-rs ayni trait arkasinda)
//!   - buffer    : izleyici tarafi assembler — dogrula + yeniden insa (~200ms playout, §5)
//!   - mesh      : mesh repair — dusen parent yerine yedek terfi (§3)
//!
//! WebRTC kasitli olarak trait sinirinda birakildi: FEC/mesh/kripto boru hatti
//! loopback uzerinde simdi test edilebilir, uretim transport'u sonra takilir.
pub mod buffer;
pub mod chunk;
pub mod crypto;
pub mod fec;
pub mod ingest;
pub mod mesh;
pub mod transport;
