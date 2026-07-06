//! COK-PARENT FEC MESH, GERCEK WebRTC uzerinde (MVP-1 capstone).
//!
//! Topoloji (hepsi gercek RTCPeerConnection + DataChannel, in-process signaling):
//!     KAYNAK --(manifest)------------------------------> IZLEYICI
//!     KAYNAK --(shard_i)--> RELAY_i --(cut-through)-----> IZLEYICI     (i = 0..k)
//!
//! Yayinin ortasinda RELAY_0'in PeerConnection'lari GERCEKTEN kapatilir (churn).
//! Beklenen: izleyici k=6/m=4 FEC ile 5/6 shard'dan blogu kurtarir -> 0 donma.
//! Bu, spike + Loopback + tek-hop WebRTC dogrulamalarinin gercek cok-hop birlesimi.
use bytes::Bytes;
use std::error::Error;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::time::{sleep, timeout, Duration};

use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::{APIBuilder, API};
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::RTCPeerConnection;

use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, Identity};
use peer_engine::fec::Fec;

const BLOCKS: u64 = 120;
const KILL_AT: u64 = 60;
const DATA: usize = 4;
const PARITY: usize = 2; // k = 6, m = 4

type Recv = Arc<dyn Fn(Bytes) + Send + Sync>;

fn build_api() -> Result<API, Box<dyn Error>> {
    let mut m = MediaEngine::default();
    let registry = register_default_interceptors(Registry::new(), &mut m)?;
    Ok(APIBuilder::new().with_media_engine(m).with_interceptor_registry(registry).build())
}

async fn signal(off: &RTCPeerConnection, ans: &RTCPeerConnection) -> Result<(), Box<dyn Error>> {
    let offer = off.create_offer(None).await?;
    let mut g1 = off.gathering_complete_promise().await;
    off.set_local_description(offer).await?;
    let _ = g1.recv().await;
    ans.set_remote_description(off.local_description().await.ok_or("no ld")?).await?;
    let answer = ans.create_answer(None).await?;
    let mut g2 = ans.gathering_complete_promise().await;
    ans.set_local_description(answer).await?;
    let _ = g2.recv().await;
    off.set_remote_description(ans.local_description().await.ok_or("no ld2")?).await?;
    Ok(())
}

/// Bir yonlu kenar kur: offerer bir DataChannel acar, answerer gelen mesajlari `on_recv`'e verir.
/// Doner: (gonderen dc, offerer pc, answerer pc). PC'ler kapanmasin diye cagiran saklamali.
async fn make_edge(
    api: &API,
    label: &str,
    on_recv: Recv,
) -> Result<(Arc<RTCDataChannel>, Arc<RTCPeerConnection>, Arc<RTCPeerConnection>), Box<dyn Error>> {
    let off = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
    let ans = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
    let opened = Arc::new(tokio::sync::Notify::new());
    let dc = off.create_data_channel(label, None).await?;
    {
        let opened = opened.clone();
        dc.on_open(Box::new(move || {
            let opened = opened.clone();
            Box::pin(async move { opened.notify_one() })
        }));
    }
    {
        let on_recv = on_recv.clone();
        ans.on_data_channel(Box::new(move |rdc: Arc<RTCDataChannel>| {
            let on_recv = on_recv.clone();
            Box::pin(async move {
                rdc.on_message(Box::new(move |msg: DataChannelMessage| {
                    let on_recv = on_recv.clone();
                    Box::pin(async move { on_recv(msg.data) })
                }));
            })
        }));
    }
    signal(&off, &ans).await?;
    let _ = timeout(Duration::from_secs(6), opened.notified()).await;
    Ok((dc, off, ans))
}

fn frame(kind: u8, payload: &[u8]) -> Bytes {
    let mut v = Vec::with_capacity(1 + payload.len());
    v.push(kind);
    v.extend_from_slice(payload);
    Bytes::from(v)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let k = DATA + PARITY;
    println!("{}", "=".repeat(68));
    println!("  COK-PARENT FEC MESH — GERCEK WebRTC (kaynak -> {} relay -> izleyici)", k);
    println!("  {} blok, blok {}'de RELAY_0 PeerConnection'i kapatiliyor (churn)", BLOCKS, KILL_AT);
    println!("{}", "=".repeat(68));

    let id = Identity::generate();
    let api = build_api()?;

    // izleyici motoru + sayaclar
    let assembler = Arc::new(Mutex::new(ViewerAssembler::new(Fec::new(DATA, PARITY), id.public())));
    let shard_ctr = Arc::new(AtomicU64::new(0));
    let viewer_recv: Recv = {
        let asm = assembler.clone();
        let ctr = shard_ctr.clone();
        Arc::new(move |data: Bytes| {
            if data.is_empty() {
                return;
            }
            let kind = data[0];
            let payload = &data[1..];
            let mut a = asm.lock().unwrap();
            match kind {
                0 => {
                    if let Some(s) = SignedManifest::from_wire(payload) {
                        a.on_manifest(s);
                    }
                }
                1 => {
                    ctr.fetch_add(1, Ordering::Relaxed);
                    if let Some(s) = Shard::decode(payload) {
                        a.on_shard(s);
                    }
                }
                _ => {}
            }
        })
    };

    let mut keep: Vec<Arc<RTCPeerConnection>> = Vec::new();

    // manifest kenari: kaynak -> izleyici (yuksek oncelikli yol)
    let (s2v_dc, s2v_off, s2v_ans) = make_edge(&api, "manifest", viewer_recv.clone()).await?;
    keep.push(s2v_off);
    keep.push(s2v_ans);

    // k relay: once relay->izleyici, sonra kaynak->relay (relay cut-through forward eder)
    let mut s2r: Vec<Arc<RTCDataChannel>> = Vec::with_capacity(k);
    let mut relay0_pcs: Vec<Arc<RTCPeerConnection>> = Vec::new();
    for i in 0..k {
        let (r2v_dc, r2v_off, r2v_ans) =
            make_edge(&api, &format!("r2v{}", i), viewer_recv.clone()).await?;
        // relay tarafinin forward closure'i: aldigini izleyiciye ilet (cut-through, buffer yok)
        let fwd = r2v_dc.clone();
        let relay_recv: Recv = Arc::new(move |data: Bytes| {
            let dc = fwd.clone();
            tokio::spawn(async move {
                let _ = dc.send(&data).await;
            });
        });
        let (s2r_dc, s2r_off, s2r_ans) =
            make_edge(&api, &format!("s2r{}", i), relay_recv).await?;

        if i == 0 {
            // RELAY_0'i oldurmek icin onun PC'lerini sakla (kaynaktan alan + izleyiciye veren)
            relay0_pcs.push(s2r_ans.clone());
            relay0_pcs.push(r2v_off.clone());
        }
        keep.push(r2v_off);
        keep.push(r2v_ans);
        keep.push(s2r_off);
        keep.push(s2r_ans);
        s2r.push(s2r_dc);
    }
    println!("  {} kenar kuruldu ({} PeerConnection). Yayin basliyor...", 1 + 2 * k, keep.len());

    // --- yayin ak ---
    let fec = Fec::new(DATA, PARITY);
    let mut killed = false;
    for seq in 0..BLOCKS {
        if seq == KILL_AT && !killed {
            killed = true;
            for pc in &relay0_pcs {
                let _ = pc.close().await; // RELAY_0 gercekten dusuyor
            }
            println!("  [blok {}] RELAY_0 kapatildi.", seq);
        }
        let block: Vec<u8> = (0..128u32).map(|x| (seq as u32 * 131 + x * 7) as u8).collect();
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
        let _ = s2v_dc.send(&frame(0, &sm.to_wire())).await;
        for (i, p) in shards.iter().enumerate() {
            let shard = Shard {
                stream_id: [7; 16],
                block_seq: seq,
                layer: 0,
                idx: i as u8,
                is_parity: i >= DATA,
                payload: p.clone(),
            };
            let _ = s2r[i].send(&frame(1, &shard.encode())).await;
        }
        sleep(Duration::from_millis(3)).await; // gercekci tempo + SCTP flush
    }
    sleep(Duration::from_millis(800)).await; // ucustaki son parcalar

    let a = assembler.lock().unwrap();
    let recovered = a.recovered;
    let verify_fail = a.verify_fail;
    let frozen = BLOCKS - recovered - verify_fail;
    let shards_rx = shard_ctr.load(Ordering::Relaxed);
    let cont = recovered as f64 / BLOCKS as f64 * 100.0;

    println!("\n  izleyiciye ulasan shard: {} (tam olsaydi {})", shards_rx, BLOCKS * k as u64);
    println!("  kurtarilan blok: {} / {}  (sureklilik %{:.1})", recovered, BLOCKS, cont);
    println!("  donuk blok: {}  |  dogrulama hatasi: {}", frozen, verify_fail);

    let verdict = frozen == 0 && verify_fail == 0 && recovered == BLOCKS;
    println!(
        "\n  SONUC: {}",
        if verdict {
            "PASS — RELAY_0 gercek WebRTC'de dustu, FEC mesh 5/6 shard'la 0 donma ile devam etti."
        } else {
            "FAIL"
        }
    );
    std::process::exit(if verdict { 0 } else { 1 });
}
