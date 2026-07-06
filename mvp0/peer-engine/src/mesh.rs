//! Mesh repair politikasi (ARCHITECTURE.md §3).
//! Izleyici k parent (slot) tutar + over-provision'li yedek havuzu. Bir parent dusunce
//! FEC boslugu aninda kapatir; MeshManager yedek adayi terfi ederek k'yi geri yukler ->
//! ikinci eszamanli kayiptan once redundans geri gelir. Boylece FEC toleransini (k-m)
//! asan KUMULATIF kayiplar bile hayatta kalir.
use std::collections::VecDeque;

pub struct MeshManager {
    slots: Vec<Option<String>>, // slot -> aktif relay id (None = dusmus, onarilmamis)
    spares: VecDeque<String>,   // over-provision'li yedek parent havuzu (tracker'dan)
    pub repairs: u64,
}

impl MeshManager {
    pub fn new(active: Vec<String>, spares: Vec<String>) -> Self {
        MeshManager { slots: active.into_iter().map(Some).collect(), spares: spares.into(), repairs: 0 }
    }

    /// Bu slot'u su an hangi relay besliyor (None = onarilmamis bosluk).
    pub fn slot_relay(&self, slot: usize) -> Option<String> {
        self.slots.get(slot).and_then(|o| o.clone())
    }

    /// Slot'u dusmus isaretle (parent kaybi tespiti).
    pub fn mark_slot_dead(&mut self, slot: usize) {
        if let Some(o) = self.slots.get_mut(slot) {
            *o = None;
        }
    }

    /// Bir relay id'sinin hangi slot'ta oldugunu bulup dusmus isaretler (baglanti kopmasi).
    pub fn mark_dead_relay(&mut self, relay: &str) -> Option<usize> {
        for (s, o) in self.slots.iter_mut().enumerate() {
            if o.as_deref() == Some(relay) {
                *o = None;
                return Some(s);
            }
        }
        None
    }

    /// Bos slot'a yedekten parent terfi et. Yedek yoksa None (redundans dusuk kalir).
    pub fn repair(&mut self, slot: usize) -> Option<String> {
        if self.slots.get(slot).map(|o| o.is_some()).unwrap_or(true) {
            return None; // slot zaten saglam
        }
        let spare = self.spares.pop_front()?;
        self.slots[slot] = Some(spare.clone());
        self.repairs += 1;
        Some(spare)
    }

    pub fn active_count(&self) -> usize {
        self.slots.iter().filter(|o| o.is_some()).count()
    }

    pub fn spares_left(&self) -> usize {
        self.spares.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm() -> MeshManager {
        MeshManager::new(
            (0..6).map(|i| format!("r{}", i)).collect(),
            (6..10).map(|i| format!("r{}", i)).collect(),
        )
    }

    #[test]
    fn repair_restores_active_count() {
        let mut m = mm();
        assert_eq!(m.active_count(), 6);
        m.mark_slot_dead(2);
        assert_eq!(m.active_count(), 5);
        let spare = m.repair(2).unwrap();
        assert_eq!(spare, "r6");
        assert_eq!(m.active_count(), 6);
        assert_eq!(m.repairs, 1);
        assert_eq!(m.slot_relay(2), Some("r6".into()));
    }

    #[test]
    fn repair_noop_when_slot_alive() {
        let mut m = mm();
        assert_eq!(m.repair(0), None); // saglam slot onarilmaz
        assert_eq!(m.spares_left(), 4);
    }

    #[test]
    fn spares_exhaust_then_redundancy_drops() {
        let mut m = mm();
        for slot in 0..4 {
            m.mark_slot_dead(slot);
            assert!(m.repair(slot).is_some());
        }
        assert_eq!(m.spares_left(), 0);
        assert_eq!(m.active_count(), 6); // 4 kayip, 4 yedek -> hala tam
        m.mark_slot_dead(4);
        assert_eq!(m.repair(4), None); // yedek bitti
        assert_eq!(m.active_count(), 5); // redundans artik dusuyor
    }

    #[test]
    fn mark_dead_relay_finds_slot() {
        let mut m = mm();
        assert_eq!(m.mark_dead_relay("r3"), Some(3));
        assert_eq!(m.active_count(), 5);
        assert_eq!(m.mark_dead_relay("yok"), None);
    }
}
