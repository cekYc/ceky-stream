//! CANLI EKRAN YAKALAMA INGEST — gercek zamanli, akis (pipe) tabanli.
//!
//! Akis:  ffmpeg gdigrab (ekran) -> h264_nvenc (LL) -> stdout -> [bu program stdin]
//! Program stdin'i CANLI okur, geldikce bloklara boler, her blogu FEC'le sharda ayirir,
//! imzali manifest uretir, 1 shard dusurur (parent kaybi), motorla geri kurar.
//! Ham girdiyi --raw'a tee'ler; geri kurulani --out'a yazar -> bayt-tam karsilastirma
//! + ffmpeg decode (script) canli yakalanan videonun bozulmadan gectigini kanitlar.
use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, Identity};
use peer_engine::fec::Fec;
use std::fs::File;
use std::io::{Read, Write};

const DATA: usize = 4;
const PARITY: usize = 2; // k=6, m=4
const BLOCK_SIZE: usize = 4096;

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn process_block(va: &mut ViewerAssembler, fec: &Fec, id: &Identity, seq: u64, block: &[u8], k: usize) {
    let shards = fec.encode_block(block);
    let hashes: Vec<[u8; 32]> = shards.iter().map(|s| crypto::hash(s)).collect();
    let manifest = Manifest {
        stream_id: [7; 16],
        block_seq: seq,
        layer: 0,
        block_len: block.len() as u32,
        ts_ms: seq,
        shard_hashes: hashes,
    };
    va.on_manifest(SignedManifest::create(id, manifest));
    let drop_idx = (seq as usize) % k; // canli: her blokta 1 parent'i dusur
    for (i, p) in shards.iter().enumerate() {
        if i == drop_idx {
            continue;
        }
        va.on_shard(Shard {
            stream_id: [7; 16],
            block_seq: seq,
            layer: 0,
            idx: i as u8,
            is_parity: i >= DATA,
            payload: p.clone(),
        });
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let raw_path = arg(&args, "--raw").expect("--raw <dosya> ister");
    let out_path = arg(&args, "--out").expect("--out <dosya> ister");
    let block_size: usize = arg(&args, "--block").and_then(|s| s.parse().ok()).unwrap_or(BLOCK_SIZE);
    let k = DATA + PARITY;

    let id = Identity::generate();
    let fec = Fec::new(DATA, PARITY);
    let mut va = ViewerAssembler::new(Fec::new(DATA, PARITY), id.public());
    va.keep_output();

    let mut raw_file = File::create(&raw_path).expect("raw acilamadi");
    let stdin = std::io::stdin();
    let mut lock = stdin.lock();
    let mut buf = vec![0u8; 65536];
    let mut acc: Vec<u8> = Vec::new();
    let mut seq: u64 = 0;

    // CANLI okuma: ffmpeg encode ettikce gelen baytlari isle
    loop {
        let n = lock.read(&mut buf).expect("stdin okuma");
        if n == 0 {
            break; // pipe kapandi (yakalama bitti)
        }
        raw_file.write_all(&buf[..n]).expect("raw yazma");
        acc.extend_from_slice(&buf[..n]);
        while acc.len() >= block_size {
            let block: Vec<u8> = acc.drain(..block_size).collect();
            process_block(&mut va, &fec, &id, seq, &block, k);
            seq += 1;
        }
    }
    if !acc.is_empty() {
        process_block(&mut va, &fec, &id, seq, &acc, k);
        seq += 1;
    }

    // geri kurulan bloklari seq sirasinda birlestir
    let map = va.take_output();
    let mut out = Vec::new();
    let mut missing = 0u64;
    for s in 0..seq {
        match map.get(&s) {
            Some(b) => out.extend_from_slice(b),
            None => missing += 1,
        }
    }
    File::create(&out_path).expect("out acilamadi").write_all(&out).expect("out yazma");

    println!("capture_ingest: {} blok islendi, {} kurtarildi, {} eksik, dogrulama hatasi {}", seq, va.recovered, missing, va.verify_fail);
    println!("  ham girdi -> {} ; geri kurulan -> {} ({} bayt)", raw_path, out_path, out.len());
    let ok = missing == 0 && va.verify_fail == 0 && seq > 0;
    println!("  motor sonucu: {}", if ok { "geri kurma tam (script cmp+decode dogrular)" } else { "EKSIK" });
    std::process::exit(if ok { 0 } else { 1 });
}
