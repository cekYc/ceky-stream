//! peer_node — AYRI PROCESS'ler arasi, TRACKER uzerinden signaling + CANLI MESH REPAIR.
//!
//! Yayinci/relay ve izleyici ayri OS process'leridir. SDP offer/answer Go tracker'in
//! `signal` relay'i uzerinden gecer (tracker medya tasimaz). Baglanti kurulunca motorun
//! imzali Manifest + shard'lari gercek DataChannel'dan akar; izleyici self-sovereign
//! kanal slug'indan (= yayinci pubkey) imzalari dogrular.
//!
//! CANLI REPAIR: izleyici parent'inin `RTCPeerConnectionState`'ini izler. Parent
//! dustugunde (Disconnected/Failed/Closed) tracker'dan taze aday ister (`watch`),
//! yedek parent'a yeni PeerConnection kurup terfi eder ve yayina devam eder.
//!
//! Kullanim:
//!   peer_node --role broadcaster [--blocks N] [--base OFFSET]   (kanal slug'ini yazar)
//!   peer_node --role viewer --channel <slug>
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::error::Error;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{sleep, Duration};

use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::setting_engine::SettingEngine;
use webrtc::api::{APIBuilder, API};
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice::mdns::MulticastDnsMode;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;

use peer_engine::buffer::ViewerAssembler;
use peer_engine::chunk::{Manifest, Shard, SignedManifest};
use peer_engine::crypto::{self, verifying_key_from_slug, Identity};
use peer_engine::fec::Fec;

const DATA: usize = 4;
const PARITY: usize = 2; // k=6, m=4
const SEED: [u8; 32] = [0x11; 32]; // demo yayinci sabit tohumu -> deterministik kanal
const REPAIR_THRESHOLD: u64 = 15; // repair sonrasi bu kadar YENI blok gelirse PASS

#[derive(Serialize, Deserialize, Default)]
struct Msg {
    #[serde(rename = "type")]
    typ: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    channel: Option<String>,
    #[serde(default, rename = "peerId", skip_serializing_if = "Option::is_none")]
    peer_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    candidates: Option<Vec<Candidate>>,
    #[serde(default, rename = "selfId", skip_serializing_if = "Option::is_none")]
    self_id: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Candidate {
    #[serde(rename = "peerId")]
    peer_id: String,
}

// izleyicinin repair durumu: aktif parent + olu parent kumesi
struct RState {
    current: Option<String>,
    dead: HashSet<String>,
}

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn build_api() -> Result<API, Box<dyn Error>> {
    let mut m = MediaEngine::default();
    let registry = register_default_interceptors(Registry::new(), &mut m)?;
    let mut se = SettingEngine::default();
    se.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled); // process'ler arasi: ham IP adayi
    Ok(APIBuilder::new()
        .with_media_engine(m)
        .with_interceptor_registry(registry)
        .with_setting_engine(se)
        .build())
}

fn produce(seq: u64) -> Vec<u8> {
    (0..128u32).map(|x| (seq as u32).wrapping_mul(131).wrapping_add(x * 7) as u8).collect()
}

fn to_line(m: Msg) -> String {
    serde_json::to_string(&m).unwrap()
}

// yayincinin baglanti kurulunca akitacagi yayin (block_seq = base + i)
fn attach_stream(dc: Arc<RTCDataChannel>, id: Arc<Identity>, base: u64, blocks: u64) {
    let dcx = dc.clone();
    dc.on_open(Box::new(move || {
        Box::pin(async move {
            let fec = Fec::new(DATA, PARITY);
            for i in 0..blocks {
                let seq = base + i;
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
                let mut mf = vec![0u8];
                mf.extend_from_slice(&sm.to_wire());
                if dcx.send(&Bytes::from(mf)).await.is_err() {
                    return; // baglanti koptu
                }
                for (j, p) in shards.iter().enumerate() {
                    let shard = Shard {
                        stream_id: [7; 16],
                        block_seq: seq,
                        layer: 0,
                        idx: j as u8,
                        is_parity: j >= DATA,
                        payload: p.clone(),
                    };
                    let mut sf = vec![1u8];
                    sf.extend_from_slice(&shard.encode());
                    let _ = dcx.send(&Bytes::from(sf)).await;
                }
                sleep(Duration::from_millis(3)).await;
            }
        })
    }));
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let role = arg(&args, "--role").unwrap_or_default();
    let tracker = arg(&args, "--tracker").unwrap_or_else(|| "127.0.0.1:7000".into());
    let blocks: u64 = arg(&args, "--blocks").and_then(|s| s.parse().ok()).unwrap_or(60);
    let base: u64 = arg(&args, "--base").and_then(|s| s.parse().ok()).unwrap_or(0);

    // tracker baglantisi (birkac deneme)
    let mut stream = None;
    for _ in 0..10 {
        if let Ok(s) = TcpStream::connect(&tracker).await {
            stream = Some(s);
            break;
        }
        sleep(Duration::from_millis(300)).await;
    }
    let (rd, mut wr) = stream.ok_or("tracker'a baglanilamadi")?.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if wr.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            let _ = wr.write_all(b"\n").await;
        }
    });

    let api = build_api()?;
    let mut lines = BufReader::new(rd).lines();

    if role == "broadcaster" {
        let id = Arc::new(Identity::from_seed(&SEED)); // icerik imza kimligi (= kanal)
        let channel = id.channel_slug();
        let node_id = Identity::generate().channel_slug(); // ag kimligi (distinct)
        println!("CHANNEL={}", channel);
        println!("parent hazir (node {}..., base {})", &node_id[..8], base);
        let _ = tx.send(to_line(Msg {
            typ: "publish".into(),
            role: Some("broadcaster".into()),
            channel: Some(channel.clone()),
            peer_id: Some(node_id.clone()),
            ..Default::default()
        }));

        let mut pc: Option<Arc<RTCPeerConnection>> = None;
        let mut served = false;
        while let Some(line) = lines.next_line().await? {
            let msg: Msg = match serde_json::from_str(&line) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if msg.typ != "signal" {
                continue;
            }
            let from = msg.from.clone().unwrap_or_default();
            let data = msg.data.clone().unwrap_or(Value::Null);
            match data["kind"].as_str().unwrap_or("") {
                "want" if !served => {
                    served = true;
                    let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
                    let dc = p.create_data_channel("media", None).await?;
                    attach_stream(dc, id.clone(), base, blocks);
                    let offer = p.create_offer(None).await?;
                    let mut g = p.gathering_complete_promise().await;
                    p.set_local_description(offer).await?;
                    let _ = g.recv().await;
                    let ld = p.local_description().await.ok_or("no ld")?;
                    let _ = tx.send(to_line(Msg {
                        typ: "signal".into(),
                        to: Some(from),
                        data: Some(json!({"kind":"offer","sdp":ld.sdp})),
                        ..Default::default()
                    }));
                    pc = Some(p);
                }
                "answer" => {
                    if let Some(p) = &pc {
                        let sdp = data["sdp"].as_str().unwrap_or("").to_string();
                        p.set_remote_description(RTCSessionDescription::answer(sdp)?).await?;
                        println!("parent: answer alindi, yayin akiyor");
                    }
                }
                _ => {}
            }
        }
    } else {
        // ---------- IZLEYICI (canli repair) ----------
        let channel = arg(&args, "--channel").ok_or("izleyici --channel <slug> ister")?;
        let pubkey = verifying_key_from_slug(&channel).ok_or("gecersiz kanal slug")?;
        let viewer_id = Identity::generate().channel_slug();
        let assembler = Arc::new(Mutex::new(ViewerAssembler::new(Fec::new(DATA, PARITY), pubkey)));
        let rstate = Arc::new(Mutex::new(RState { current: None, dead: HashSet::new() }));
        let drop_mark = Arc::new(AtomicU64::new(u64::MAX)); // repair aninda recovered

        // mode: "simple" -> recovered>=blocks; "repair" -> drop sonrasi >= THRESHOLD yeni blok
        let mode = arg(&args, "--mode").unwrap_or_else(|| "simple".into());
        {
            let asm = assembler.clone();
            let dm = drop_mark.clone();
            let mode = mode.clone();
            let expect = blocks;
            tokio::spawn(async move {
                loop {
                    sleep(Duration::from_millis(150)).await;
                    let (rec, vf) = {
                        let a = asm.lock().unwrap();
                        (a.recovered, a.verify_fail)
                    };
                    let done = if mode == "repair" {
                        let mark = dm.load(Ordering::Relaxed);
                        mark != u64::MAX && rec >= mark + REPAIR_THRESHOLD
                    } else {
                        rec >= expect
                    };
                    if done {
                        println!(
                            "izleyici: {} blok kurtarildi (mode {}, dogrulama hatasi {})",
                            rec, mode, vf
                        );
                        println!("SONUC: {}", if vf == 0 { "PASS" } else { "FAIL" });
                        std::process::exit(if vf == 0 { 0 } else { 1 });
                    }
                }
            });
        }
        // zaman asimi
        tokio::spawn(async move {
            sleep(Duration::from_secs(30)).await;
            eprintln!("izleyici: zaman asimi -> FAIL");
            std::process::exit(1);
        });

        let _ = tx.send(to_line(Msg {
            typ: "watch".into(),
            role: Some("viewer".into()),
            channel: Some(channel.clone()),
            peer_id: Some(viewer_id.clone()),
            ..Default::default()
        }));

        let mut pc: Option<Arc<RTCPeerConnection>> = None;
        while let Some(line) = lines.next_line().await? {
            let msg: Msg = match serde_json::from_str(&line) {
                Ok(m) => m,
                Err(_) => continue,
            };
            match msg.typ.as_str() {
                "parents" => {
                    // sadece parent araniyorken (current None) sec
                    let pick = {
                        let st = rstate.lock().unwrap();
                        if st.current.is_some() {
                            None
                        } else {
                            msg.candidates
                                .unwrap_or_default()
                                .into_iter()
                                .map(|c| c.peer_id)
                                .find(|p| !st.dead.contains(p))
                        }
                    };
                    match pick {
                        Some(parent) => {
                            rstate.lock().unwrap().current = Some(parent.clone());
                            println!("izleyici: parent {}... secildi, baglaniliyor", &parent[..8]);
                            let _ = tx.send(to_line(Msg {
                                typ: "signal".into(),
                                to: Some(parent),
                                data: Some(json!({"kind":"want"})),
                                ..Default::default()
                            }));
                        }
                        None => {
                            // uygun aday yok -> tekrar dene
                            sleep(Duration::from_millis(400)).await;
                            let _ = tx.send(to_line(Msg {
                                typ: "watch".into(),
                                channel: Some(channel.clone()),
                                peer_id: Some(viewer_id.clone()),
                                ..Default::default()
                            }));
                        }
                    }
                }
                "signal" => {
                    let from = msg.from.clone().unwrap_or_default();
                    let data = msg.data.clone().unwrap_or(Value::Null);
                    if data["kind"].as_str() != Some("offer") {
                        continue;
                    }
                    let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);

                    // baglanti-durumu izleyici -> parent dusunce repair tetikle
                    {
                        let rstate = rstate.clone();
                        let asm = assembler.clone();
                        let dm = drop_mark.clone();
                        let tx2 = tx.clone();
                        let ch = channel.clone();
                        let vid = viewer_id.clone();
                        let parent = from.clone();
                        p.on_peer_connection_state_change(Box::new(move |s: RTCPeerConnectionState| {
                            let rstate = rstate.clone();
                            let asm = asm.clone();
                            let dm = dm.clone();
                            let tx2 = tx2.clone();
                            let ch = ch.clone();
                            let vid = vid.clone();
                            let parent = parent.clone();
                            Box::pin(async move {
                                let down = matches!(
                                    s,
                                    RTCPeerConnectionState::Failed
                                        | RTCPeerConnectionState::Disconnected
                                        | RTCPeerConnectionState::Closed
                                );
                                if !down {
                                    return;
                                }
                                let mut st = rstate.lock().unwrap();
                                if st.current.as_deref() != Some(parent.as_str()) {
                                    return; // eski/ilgisiz baglanti
                                }
                                st.current = None;
                                st.dead.insert(parent.clone());
                                drop(st);
                                let rec = asm.lock().unwrap().recovered;
                                dm.store(rec, Ordering::Relaxed);
                                eprintln!(
                                    "izleyici: parent {}... dustu ({:?}) -> tracker'dan yedek isteniyor",
                                    &parent[..8.min(parent.len())],
                                    s
                                );
                                let _ = tx2.send(to_line(Msg {
                                    typ: "watch".into(),
                                    role: Some("viewer".into()),
                                    channel: Some(ch.clone()),
                                    peer_id: Some(vid.clone()),
                                    ..Default::default()
                                }));
                            })
                        }));
                    }

                    // gelen DataChannel -> motor
                    {
                        let asm = assembler.clone();
                        p.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
                            let asm = asm.clone();
                            Box::pin(async move {
                                dc.on_message(Box::new(move |m: DataChannelMessage| {
                                    let asm = asm.clone();
                                    Box::pin(async move {
                                        if m.data.is_empty() {
                                            return;
                                        }
                                        let kind = m.data[0];
                                        let payload = &m.data[1..];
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
                                    })
                                }));
                            })
                        }));
                    }

                    let sdp = data["sdp"].as_str().unwrap_or("").to_string();
                    p.set_remote_description(RTCSessionDescription::offer(sdp)?).await?;
                    let answer = p.create_answer(None).await?;
                    let mut g = p.gathering_complete_promise().await;
                    p.set_local_description(answer).await?;
                    let _ = g.recv().await;
                    let ld = p.local_description().await.ok_or("no ld")?;
                    let _ = tx.send(to_line(Msg {
                        typ: "signal".into(),
                        to: Some(from),
                        data: Some(json!({"kind":"answer","sdp":ld.sdp})),
                        ..Default::default()
                    }));
                    println!("izleyici: baglandi, veri akiyor");
                    pc = Some(p);
                }
                _ => {}
            }
        }
        drop(pc);
    }
    Ok(())
}
