//! MESH REPAIR DEMO — repair'in FEC'in OTESINDE deger kattigini gosterir.
//!
//! k=6/m=4 FEC 2 kayba dayanir. Ama churn KUMULATIF: farkli slotlardan 3 parent
//! olur (blok 30/60/90). Gercek motor + Loopback uzerinde iki kol:
//!   repair KAPALI : 3. kayiptan sonra 3 shard < m=4 -> yayin donar.
//!   repair ACIK   : her dusen slot yedekten terfi -> hep 6 parent -> 0 donma.
use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, Identity};
use peer_engine::fec::Fec;
use peer_engine::mesh::MeshManager;
use peer_engine::transport::{Loopback, Transport};
use std::cell::RefCell;
use std::rc::Rc;

const BLOCKS: u64 = 120;
const DATA: usize = 4;
const PARITY: usize = 2; // k = 6, m = 4
const SPARES: usize = 4;

fn produce(seq: u64) -> Vec<u8> {
    (0..128u32).map(|x| (seq as u32 * 131 + x * 7) as u8).collect()
}

// hangi blokta hangi slot'un parent'i olur (kumulatif 3 kayip > parity 2)
fn kill_at(seq: u64) -> Option<usize> {
    match seq {
        30 => Some(0),
        60 => Some(1),
        90 => Some(2),
        _ => None,
    }
}

struct Arm {
    repair: bool,
    repairs: u64,
    recovered: u64,
    frozen: u64,
}

fn run(repair: bool) -> Arm {
    let k = DATA + PARITY;
    let id = Identity::generate();
    let net = Loopback::new();
    let va = Rc::new(RefCell::new(ViewerAssembler::new(Fec::new(DATA, PARITY), id.public())));

    // izleyici: manifest + shard'lari motora ver
    {
        let va = va.clone();
        net.on(
            "v",
            Rc::new(RefCell::new(move |kind: u8, dat: &[u8]| match kind {
                0 => {
                    if let Some(s) = SignedManifest::from_wire(dat) {
                        va.borrow_mut().on_manifest(s);
                    }
                }
                1 => {
                    if let Some(s) = Shard::decode(dat) {
                        va.borrow_mut().on_shard(s);
                    }
                }
                _ => {}
            })),
        );
    }

    // aktif + yedek TUM relay'ler cut-through forward eder (yedekler terfi edene dek bosta)
    for i in 0..(k + SPARES) {
        let net_fwd = net.clone();
        net.on(
            &format!("r{}", i),
            Rc::new(RefCell::new(move |kind: u8, dat: &[u8]| {
                if kind == 1 {
                    net_fwd.send("v", 1, dat);
                }
            })),
        );
    }

    let mut mm = MeshManager::new(
        (0..k).map(|i| format!("r{}", i)).collect(),
        (k..k + SPARES).map(|i| format!("r{}", i)).collect(),
    );

    let fec = Fec::new(DATA, PARITY);
    for seq in 0..BLOCKS {
        if let Some(slot) = kill_at(seq) {
            if let Some(relay) = mm.slot_relay(slot) {
                net.drop_node(&relay); // parent gercekten dusuyor
                mm.mark_slot_dead(slot);
                if repair {
                    let _ = mm.repair(slot); // yedekten terfi; yeni relay zaten forward ediyor
                }
            }
        }
        let block = produce(seq);
        let shards = fec.encode_block(&block);
        let hashes: Vec<[u8; 32]> = shards.iter().map(|s| crypto::hash(s)).collect();
        let manifest = Manifest {
            stream_id: [7; 16],
            block_seq: seq,
            layer: 0,
            block_len: block.len() as u32,
            ts_ms: seq,
            shard_hashes: hashes,
        };
        let sm = SignedManifest::create(&id, manifest);
        net.send("v", 0, &sm.to_wire());

        // her slot'u su an ona atanmis relay'e yolla (repair sonrasi yedek olabilir)
        for slot in 0..k {
            if let Some(relay) = mm.slot_relay(slot) {
                let shard = Shard {
                    stream_id: [7; 16],
                    block_seq: seq,
                    layer: 0,
                    idx: slot as u8,
                    is_parity: slot >= DATA,
                    payload: shards[slot].clone(),
                };
                net.send(&relay, 1, &shard.encode());
            }
        }
        net.pump();
    }

    let v = va.borrow();
    let recovered = v.recovered;
    let frozen = BLOCKS - recovered - v.verify_fail;
    Arm { repair, repairs: mm.repairs, recovered, frozen }
}

fn main() {
    println!("{}", "=".repeat(70));
    println!("  MESH REPAIR DEMO — k=6/m=4, blok 30/60/90'da 3 farkli parent olur");
    println!("  (kumulatif 3 kayip > FEC toleransi 2)");
    println!("{}", "=".repeat(70));

    let arms = [run(false), run(true)];
    println!(
        "\n  {:<22} {:>8} {:>8} {:>8} {:>11}",
        "kol", "onarim", "insa", "donuk", "sureklilik"
    );
    println!("  {}", "-".repeat(60));
    for a in &arms {
        let label = if a.repair { "repair ACIK" } else { "repair KAPALI" };
        let cont = a.recovered as f64 / BLOCKS as f64 * 100.0;
        println!(
            "  {:<22} {:>8} {:>8} {:>8} {:>10.1}%",
            label, a.repairs, a.recovered, a.frozen, cont
        );
    }
    println!("\n  -> FEC tek basina 2 kaybi orter ama 3. kumulatif kayipta donar;");
    println!("     mesh repair yedekten terfi ederek redundansi geri yukler -> 0 donma.");
}
