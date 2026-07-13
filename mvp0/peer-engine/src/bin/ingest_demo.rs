//! INGEST DEMO — gercek NVENC H.264 -> FEC boru hatti -> bayt-tam geri kurma.
//!
//! Girdi: ffmpeg h264_nvenc ile encode edilmis Annex-B .h264 dosyasi.
//! Her blok icin: FEC(k=6,m=4) shard'lara boler, imzali manifest uretir, HER BLOKTA
//! 1 shard'i dusurur (parent kaybi simulasyonu), sonra izleyici motoru (zero-trust dogrulama
//! + FEC) blogu geri kurar. Cikti dosyasi girdiyle BAYT-TAM esit olmali; ffprobe ile hala
//! gecerli/cozulebilir H.264 oldugu dogrulanir (script).
use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, Identity};
use peer_engine::fec::Fec;
use peer_engine::ingest;
use std::fs;

const DATA: usize = 4;
const PARITY: usize = 2; // k=6, m=4
const BLOCK_SIZE: usize = 1024;

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let in_path = arg(&args, "--in").expect("--in <h264> ister");
    let out_path = arg(&args, "--out").expect("--out <h264> ister");
    let block_size: usize = arg(&args, "--block").and_then(|s| s.parse().ok()).unwrap_or(BLOCK_SIZE);

    let input = fs::read(&in_path).expect("girdi okunamadi");
    let blocks = ingest::split_blocks(&input, block_size);
    let nals = ingest::count_nals(&input);
    let k = DATA + PARITY;

    println!("{}", "=".repeat(66));
    println!("  INGEST DEMO — NVENC H.264 -> FEC({},{}) -> geri kurma", DATA, PARITY);
    println!(
        "  girdi: {} bayt, {} NAL birimi, {} blok (x{} bayt), her blokta 1 shard dusuk",
        input.len(),
        nals,
        blocks.len(),
        block_size
    );
    println!("{}", "=".repeat(66));

    let id = Identity::generate();
    let fec = Fec::new(DATA, PARITY);
    let mut va = ViewerAssembler::new(Fec::new(DATA, PARITY), id.public());
    va.keep_output();

    for (i, blk) in blocks.iter().enumerate() {
        let seq = i as u64;
        let shards = fec.encode_block(blk);
        let hashes: Vec<[u8; 32]> = shards.iter().map(|s| crypto::hash(s)).collect();
        let manifest = Manifest {
            stream_id: [7; 16],
            block_seq: seq,
            layer: 0,
            block_len: blk.len() as u32,
            ts_ms: 0,
            shard_hashes: hashes,
        };
        let sm = SignedManifest::create(&id, manifest);
        va.on_manifest(sm);

        let drop_idx = i % k; // her blokta farkli bir parent'i dusur
        for (j, p) in shards.iter().enumerate() {
            if j == drop_idx {
                continue; // 1 shard eksik -> FEC kurtarmali
            }
            let shard = Shard {
                stream_id: [7; 16],
                block_seq: seq,
                layer: 0,
                idx: j as u8,
                is_parity: j >= DATA,
                payload: p.clone(),
            };
            va.on_shard(shard);
        }
    }

    // kurtarilan bloklari seq sirasinda birlestir
    let out_map = va.take_output();
    let mut output = Vec::with_capacity(input.len());
    let mut missing = 0;
    for seq in 0..blocks.len() as u64 {
        match out_map.get(&seq) {
            Some(b) => output.extend_from_slice(b),
            None => missing += 1,
        }
    }
    fs::write(&out_path, &output).expect("cikti yazilamadi");

    let exact = output == input;
    println!("\n  kurtarilan blok: {}/{}", va.recovered, blocks.len());
    println!("  eksik blok: {}  |  dogrulama hatasi: {}", missing, va.verify_fail);
    println!("  cikti {} bayt -> girdiyle bayt-tam esit: {}", output.len(), exact);
    let pass = exact && va.verify_fail == 0 && missing == 0;
    println!("\n  SONUC: {}", if pass { "PASS (script ffprobe ile gecerlilik dogrular)" } else { "FAIL" });
    std::process::exit(if pass { 0 } else { 1 });
}
