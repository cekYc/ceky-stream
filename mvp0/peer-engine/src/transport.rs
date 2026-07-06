//! Transport sinirinda soyutlama. Uretimde webrtc-rs / quinn ayni `Transport`'u
//! uygular; burada testler ve demo icin in-process `Loopback` var.
//!
//! `kind`: 0 = manifest, 1 = shard (cut-through: relay 1'leri aninda iletir).
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

pub trait Transport {
    fn send(&self, to: &str, kind: u8, data: &[u8]);
}

pub type Handler = Rc<RefCell<dyn FnMut(u8, &[u8])>>;

/// Senkron, kuyruk-tabanli in-process ag. `pump()` kuyrugu bosaltir.
/// Cut-through'u modeller: relay handler'i mesaji alir almaz tekrar `send` eder.
pub struct Loopback {
    q: RefCell<VecDeque<(String, u8, Vec<u8>)>>,
    handlers: RefCell<HashMap<String, Handler>>,
    dropped: RefCell<HashSet<String>>,
    pub delivered: RefCell<u64>,
}

impl Loopback {
    pub fn new() -> Rc<Self> {
        Rc::new(Loopback {
            q: RefCell::new(VecDeque::new()),
            handlers: RefCell::new(HashMap::new()),
            dropped: RefCell::new(HashSet::new()),
            delivered: RefCell::new(0),
        })
    }

    pub fn on(&self, id: &str, h: Handler) {
        self.handlers.borrow_mut().insert(id.to_string(), h);
    }

    /// Bir node'u "oldur" (churn): artik ona teslimat yapilmaz, forward'lari durur.
    pub fn drop_node(&self, id: &str) {
        self.dropped.borrow_mut().insert(id.to_string());
    }

    pub fn pump(&self) {
        loop {
            let item = self.q.borrow_mut().pop_front();
            let (to, kind, data) = match item {
                Some(x) => x,
                None => break,
            };
            if self.dropped.borrow().contains(&to) {
                continue;
            }
            let h = self.handlers.borrow().get(&to).cloned();
            if let Some(h) = h {
                *self.delivered.borrow_mut() += 1;
                (h.borrow_mut())(kind, &data);
            }
        }
    }
}

impl Transport for Loopback {
    fn send(&self, to: &str, kind: u8, data: &[u8]) {
        if self.dropped.borrow().contains(to) {
            return; // olu node'a gonderme
        }
        self.q.borrow_mut().push_back((to.to_string(), kind, data.to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivers_and_respects_drop() {
        let net = Loopback::new();
        let hits = Rc::new(RefCell::new(0u32));
        let h = hits.clone();
        net.on("a", Rc::new(RefCell::new(move |_k: u8, _d: &[u8]| *h.borrow_mut() += 1)));
        net.send("a", 1, b"x");
        net.pump();
        assert_eq!(*hits.borrow(), 1);
        net.drop_node("a");
        net.send("a", 1, b"y");
        net.pump();
        assert_eq!(*hits.borrow(), 1); // dusurulduyse teslim yok
    }
}
