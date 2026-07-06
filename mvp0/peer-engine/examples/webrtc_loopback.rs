//! GERCEK WebRTC uzerinde motor dogrulamasi (MVP-0 -> MVP-1 kopru adimi).
//!
//! Iki in-process RTCPeerConnection (webrtc-rs 0.17), non-trickle signaling.
//! Uretim `Shard` + imzali `Manifest` GERCEK DataChannel'dan gecer; alici tarafta
//! motorun `ViewerAssembler`'i (kripto + FEC + zero-trust) calisir.
//!
//! Kanit senaryosu: 6 shard'dan biri (bir DATA shard'i) KASITLI gonderilmez —
//! FEC gercek WebRTC tasima uzerinde eksigi kurtarmali ve blok bayt bayt dogrulanmali.
//!
//! Ayni `Transport` sinirinin arkasindaki gercek tasima buydu; mesh entegrasyonu siradaki.
use bytes::Bytes;
use std::error::Error;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio::time::{timeout, Duration};

use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::RTCPeerConnection;

use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, Identity};
use peer_engine::fec::Fec;

fn build_api() -> Result<webrtc::api::API, Box<dyn Error>> {
    let mut m = MediaEngine::default();
    let registry = register_default_interceptors(Registry::new(), &mut m)?;
    Ok(APIBuilder::new()
        .with_media_engine(m)
        .with_interceptor_registry(registry)
        .build())
}

/// Non-trickle SDP/ICE degisimi: gathering bitene kadar bekle, tam SDP'yi aktar.
async fn signal(offerer: &RTCPeerConnection, answerer: &RTCPeerConnection) -> Result<(), Box<dyn Error>> {
    let offer = offerer.create_offer(None).await?;
    let mut g1 = offerer.gathering_complete_promise().await;
    offerer.set_local_description(offer).await?;
    let _ = g1.recv().await;
    let local = offerer.local_description().await.ok_or("offer local desc yok")?;
    answerer.set_remote_description(local).await?;

    let answer = answerer.create_answer(None).await?;
    let mut g2 = answerer.gathering_complete_promise().await;
    answerer.set_local_description(answer).await?;
    let _ = g2.recv().await;
    let local2 = answerer.local_description().await.ok_or("answer local desc yok")?;
    offerer.set_remote_description(local2).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    println!("{}", "=".repeat(66));
    println!("  GERCEK WebRTC DataChannel uzerinde motor dogrulamasi");
    println!("  6 shard'dan 1 DATA shard'i kasitli eksik -> FEC kurtarmali");
    println!("{}", "=".repeat(66));

    // --- yayin verisini uret (gercek motor) ---
    let id = Identity::generate();
    let fec = Fec::new(4, 2); // k=6, m=4
    let block: Vec<u8> = (0..128u32).map(|i| (i * 7 + 3) as u8).collect();
    let shards = fec.encode_block(&block);
    let hashes: Vec<[u8; 32]> = shards.iter().map(|s| crypto::hash(s)).collect();
    let manifest = Manifest {
        stream_id: [7; 16],
        block_seq: 0,
        layer: 0,
        block_len: block.len() as u32,
        ts_ms: 0,
        shard_hashes: hashes,
    };
    let sm = SignedManifest::create(&id, manifest);

    // gonderilecek mesajlar: [kind][payload]. kind0=manifest, kind1=shard.
    // idx=0 (bir DATA shard'i) KASITLI atlanir -> 5/6 shard gider.
    let mut payloads: Vec<Vec<u8>> = Vec::new();
    payloads.push(frame(0, &sm.to_wire()));
    for (i, p) in shards.iter().enumerate() {
        if i == 0 {
            continue; // eksik parent
        }
        let shard = Shard {
            stream_id: [7; 16],
            block_seq: 0,
            layer: 0,
            idx: i as u8,
            is_parity: i >= 4,
            payload: p.clone(),
        };
        payloads.push(frame(1, &shard.encode()));
    }

    // --- alici tarafi motoru ---
    let assembler = Arc::new(Mutex::new(ViewerAssembler::new(Fec::new(4, 2), id.public())));
    let done = Arc::new(Notify::new());

    // --- iki PeerConnection ---
    let api = build_api()?;
    let config = RTCConfiguration::default(); // ice_servers bos -> host aday (loopback)
    let pc_a = Arc::new(api.new_peer_connection(config.clone()).await?); // gonderen
    let pc_b = Arc::new(api.new_peer_connection(config).await?); // alici

    // alici: gelen DataChannel'in her mesajini motora ver
    {
        let asm = assembler.clone();
        let done = done.clone();
        pc_b.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
            let asm = asm.clone();
            let done = done.clone();
            Box::pin(async move {
                dc.on_message(Box::new(move |msg: DataChannelMessage| {
                    let asm = asm.clone();
                    let done = done.clone();
                    Box::pin(async move {
                        if msg.data.is_empty() {
                            return;
                        }
                        let kind = msg.data[0];
                        let payload = &msg.data[1..];
                        let mut a = asm.lock().unwrap();
                        match kind {
                            0 => {
                                if let Some(s) = SignedManifest::from_wire(payload) {
                                    a.on_manifest(s);
                                }
                            }
                            1 => {
                                if let Some(s) = Shard::decode(payload) {
                                    a.on_shard(s);
                                }
                            }
                            _ => {}
                        }
                        if a.recovered + a.verify_fail >= 1 {
                            done.notify_one();
                        }
                    })
                }));
            })
        }));
    }

    // gonderen: DataChannel ac, acilinca payload'lari yolla
    let dc_a = pc_a.create_data_channel("media", None).await?;
    {
        let dc = dc_a.clone();
        dc_a.on_open(Box::new(move || {
            Box::pin(async move {
                for p in payloads {
                    let _ = dc.send(&Bytes::from(p)).await;
                }
            })
        }));
    }

    // el sikisma
    signal(&pc_a, &pc_b).await?;
    println!("  PeerConnection kuruldu, DataChannel acildi, veri gonderiliyor...");

    // sonucu bekle (max 8s)
    let ok = timeout(Duration::from_secs(8), done.notified()).await.is_ok();

    let a = assembler.lock().unwrap();
    println!("\n  gelen: 5/6 shard (idx=0 DATA eksik) + imzali manifest");
    println!("  kurtarilan blok: {}", a.recovered);
    println!("  dogrulama hatasi: {}", a.verify_fail);
    let verdict = ok && a.recovered == 1 && a.verify_fail == 0;
    println!(
        "\n  SONUC: {}",
        if verdict {
            "PASS — FEC gercek WebRTC DataChannel uzerinde eksik shard'i kurtardi, blok bayt-dogru."
        } else {
            "FAIL"
        }
    );

    pc_a.close().await?;
    pc_b.close().await?;
    std::process::exit(if verdict { 0 } else { 1 });
}

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(1 + payload.len());
    v.push(kind);
    v.extend_from_slice(payload);
    v
}
