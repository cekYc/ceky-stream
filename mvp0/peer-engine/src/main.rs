//! MVP-0 demo: spike'in URETIM MOTORU icindeki hali.
//! Gercek Reed-Solomon + Ed25519 imzali manifest + BLAKE3 zero-trust + cut-through relay,
//! Loopback uzerinde. Yayinin ortasinda 1 relay oldurulur; sureklilik olculur.
//! (webrtc-rs ayni Transport trait'i arkasina takilinca ayni motor agda calisir.)
use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, Identity};
use peer_engine::fec::Fec;
use peer_engine::transport::{Loopback, Transport};
use std::cell::RefCell;
use std::rc::Rc;

const BLOCKS: u64 = 300;
const KILL_AT: u64 = 150;
const BLOCK_LEN: usize = 128;

fn produce_block(seq: u64) -> Vec<u8> {
    (0..BLOCK_LEN).map(|i| (seq as usize * 131 + i * 7) as u8).collect()
}

struct ArmResult {
    label: &'static str,
    k: usize,
    recovered: u64,
    verify_fail: u64,
    frozen: u64,
}

fn run_arm(label: &'static str, data: usize, parity: usize) -> ArmResult {
    let k = data + parity;
    let id = Identity::generate(); // yayinci kimligi (self-sovereign)
    let pubkey = id.public();
    let net = Loopback::new();

    let va = Rc::new(RefCell::new(ViewerAssembler::new(Fec::new(data, parity), pubkey)));

    // izleyici handler'i: manifest (0) ve shard (1) -> assembler (zero-trust dogrulama icinde)
    {
        let va = va.clone();
        net.on(
            "v",
            Rc::new(RefCell::new(move |kind: u8, dat: &[u8]| match kind {
                0 => {
                    if let Some(sm) = SignedManifest::from_wire(dat) {
                        va.borrow_mut().on_manifest(sm);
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

    // relay handler'lari: CUT-THROUGH — shard'i aldigi gibi izleyiciye iletir (buffer yok)
    for i in 0..k {
        let net_fwd = net.clone();
        net.on(
            &format!("r{}", i),
            Rc::new(RefCell::new(move |kind: u8, dat: &[u8]| {
                if kind == 1 {
                    net_fwd.send("v", 1, dat); // ~0 buffer, sadece ilet
                }
            })),
        );
    }

    let fec = Fec::new(data, parity);
    for seq in 0..BLOCKS {
        if seq == KILL_AT {
            net.drop_node("r0"); // yayinin ortasinda bir relay'i oldur (churn)
        }
        let block = produce_block(seq);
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
        net.send("v", 0, &sm.to_wire()); // manifest dogrudan yuksek-oncelikli yoldan

        for (i, payload) in shards.into_iter().enumerate() {
            let shard = Shard {
                stream_id: [7; 16],
                block_seq: seq,
                layer: 0,
                idx: i as u8,
                is_parity: i >= data,
                payload,
            };
            net.send(&format!("r{}", i), 1, &shard.encode()); // shard -> relay -> (cut-through) -> izleyici
        }
        net.pump();
    }

    let v = va.borrow();
    let recovered = v.recovered;
    let verify_fail = v.verify_fail;
    let frozen = BLOCKS - recovered - verify_fail;
    ArmResult { label, k, recovered, verify_fail, frozen }
}

fn main() {
    println!("{}", "=".repeat(70));
    println!("  MVP-0 MOTOR DEMO — gercek RS+Ed25519+BLAKE3, cut-through, Loopback");
    println!("  {} blok, blok {}'de 1 relay olduruluyor (churn)", BLOCKS, KILL_AT);
    println!("{}", "=".repeat(70));

    let arms = [
        run_arm("A) tek-parent (FEC yok)", 1, 0),
        run_arm("B) multi-parent FEC k=6/m=4", 4, 2),
    ];

    println!(
        "\n  {:<30} {:>6} {:>8} {:>8} {:>11}",
        "kol", "k", "insa", "donuk", "sureklilik"
    );
    println!("  {}", "-".repeat(66));
    for r in &arms {
        let cont = r.recovered as f64 / BLOCKS as f64 * 100.0;
        let warn = if r.verify_fail > 0 {
            format!("  [!] {} dogrulama hatasi", r.verify_fail)
        } else {
            String::new()
        };
        println!(
            "  {:<30} {:>6} {:>8} {:>8} {:>10.1}%{}",
            r.label, r.k, r.recovered, r.frozen, cont, warn
        );
    }
    println!("\n  -> tek relay olunce: tek-parent donar, k=6/m=4 mesh 0 donma ile devam eder.");
    println!("     (spike ile ayni sonuc, ama bu kez uretim motoru: imzali manifest + hash dogrulama)");
}
