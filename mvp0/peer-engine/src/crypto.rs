//! Self-sovereign kimlik: kanal = yayincinin Ed25519 pubkey'i (URL trust anchor).
//! Hesap/login yok. Izleyici, chunk imzalarini bu pubkey ile dogrular.
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;

/// Bir node'un kimligi (yayinci veya izleyici — herkesin keypair'i var, §8 moderasyon).
pub struct Identity {
    signing: SigningKey,
}

impl Identity {
    pub fn generate() -> Self {
        let mut csprng = OsRng;
        Identity { signing: SigningKey::generate(&mut csprng) }
    }
    /// Sabit tohumdan kimlik (deterministik kanal — demo/test icin tekrar uretilebilir).
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Identity { signing: SigningKey::from_bytes(seed) }
    }
    pub fn public(&self) -> VerifyingKey {
        self.signing.verifying_key()
    }
    pub fn sign(&self, msg: &[u8]) -> Signature {
        self.signing.sign(msg)
    }
    /// Kanal slug'i = pubkey'in kisa hex'i (URL'de tasinabilir kimlik).
    pub fn channel_slug(&self) -> String {
        hex(&self.public().to_bytes())
    }
}

pub fn verify(pk: &VerifyingKey, msg: &[u8], sig: &Signature) -> bool {
    pk.verify(msg, sig).is_ok()
}

/// Zero-trust temel tasi: shard icerik hash'i (BLAKE3, <1ms — cut-through'a uygun).
pub fn hash(data: &[u8]) -> [u8; 32] {
    *blake3::hash(data).as_bytes()
}

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{:02x}", x));
    }
    s
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Kanal slug'indan (pubkey hex) yayinci pubkey'ini geri kur — izleyici imza dogrular.
/// Self-sovereign: URL'deki slug tek basina trust anchor'i tasir.
pub fn verifying_key_from_slug(slug: &str) -> Option<VerifyingKey> {
    let bytes = hex_decode(slug)?;
    let arr: [u8; 32] = bytes.try_into().ok()?;
    VerifyingKey::from_bytes(&arr).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_roundtrip() {
        let id = Identity::generate();
        let pk = id.public();
        let msg = b"blok-manifest-baytlari";
        let sig = id.sign(msg);
        assert!(verify(&pk, msg, &sig));
    }

    #[test]
    fn tampered_message_fails() {
        let id = Identity::generate();
        let pk = id.public();
        let sig = id.sign(b"orijinal");
        assert!(!verify(&pk, b"degistirilmis", &sig)); // sahte manifest gecemez
    }

    #[test]
    fn wrong_key_fails() {
        let a = Identity::generate();
        let b = Identity::generate();
        let sig = a.sign(b"x");
        assert!(!verify(&b.public(), b"x", &sig)); // baska yayincinin imzasi tutmaz
    }

    #[test]
    fn slug_is_stable_and_64_hex() {
        let id = Identity::generate();
        assert_eq!(id.channel_slug(), id.channel_slug());
        assert_eq!(id.channel_slug().len(), 64);
    }

    #[test]
    fn slug_roundtrips_to_verifying_key() {
        // self-sovereign: slug'dan geri kurulan pubkey, imzayi dogrulayabilmeli
        let id = Identity::from_seed(&[0x11; 32]);
        let slug = id.channel_slug();
        let pk = verifying_key_from_slug(&slug).expect("slug -> pubkey");
        let sig = id.sign(b"blok");
        assert!(verify(&pk, b"blok", &sig));
        assert_eq!(pk, id.public());
    }
}
