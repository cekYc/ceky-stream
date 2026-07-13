//! mesh_node — COK-PARENT FEC + CANLI REPAIR birlesik (dagitik, gercek WebRTC + tracker).
//!
//! Izleyici k parent'tan FEC ile ceker (tek/cift kayipta sifir-donma) VE dusen parent'i
//! tracker'dan aldigi yedekle onarir (redundansi geri yukler). Tum node'lar ayri process.
//!
//! Senkron: her parent block_seq'i DUVAR SAATINDEN turer (pencere sinirina hizali) -> tum
//! parent'lar ayni an ayni blogu uretir. Her parent izleyicinin atadigi TEK shard slot'unu
//! yollar; izleyici FEC ile birlestirir. Iki parent ayni SEED ile imzalar (channel=slug),
//! distinct node id ile kayit olur.
//!
//! Kullanim:
//!   mesh_node --role parent --node p0
//!   mesh_node --role viewer --channel <slug>
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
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
use peer_engine::mesh::MeshManager;

const DATA: usize = 2;
const PARITY: usize = 2; // k=4, m=2, tolerate 2 (repair penceresinde marj)
const SEED: [u8; 32] = [0x11; 32];
const BLOCK_MS: u64 = 100; // duvar saati blok penceresi
const RUN_SECS: u64 = 24;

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
}

#[derive(Serialize, Deserialize)]
struct Candidate {
    #[serde(rename = "peerId")]
    peer_id: String,
}

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1).cloned())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn build_api() -> Result<API, Box<dyn Error>> {
    let mut m = MediaEngine::default();
    let registry = register_default_interceptors(Registry::new(), &mut m)?;
    let mut se = SettingEngine::default();
    se.set_ice_multicast_dns_mode(MulticastDnsMode::Disabled);
    Ok(APIBuilder::new()
        .with_media_engine(m)
        .with_interceptor_registry(registry)
        .with_setting_engine(se)
        .build())
}

fn produce(seq: u64) -> Vec<u8> {
    (0..128u32).map(|x| (seq as u32).wrapping_mul(131).wrapping_add(x * 7) as u8).collect()
}

// source: bir blogu FEC+imzali cerceve dizisine cevir: [manifest][shard0]..[shardk-1]
// Her cerceve [kind baytI][payload]. Relay bunlardan manifest + kendi slot'unu forward eder.
fn build_frames(fec: &Fec, id: &Identity, seq: u64, block: &[u8]) -> Vec<Vec<u8>> {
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
    let sm = SignedManifest::create(id, manifest);
    let mut frames: Vec<Vec<u8>> = Vec::with_capacity(1 + shards.len());
    let mut mf = vec![0u8];
    mf.extend_from_slice(&sm.to_wire());
    frames.push(mf);
    for (i, p) in shards.iter().enumerate() {
        let shard = Shard {
            stream_id: [7; 16],
            block_seq: seq,
            layer: 0,
            idx: i as u8,
            is_parity: i >= DATA,
            payload: p.clone(),
        };
        let mut sf = vec![1u8];
        sf.extend_from_slice(&shard.encode());
        frames.push(sf);
    }
    frames
}

fn to_line(m: Msg) -> String {
    serde_json::to_string(&m).unwrap()
}

// parent: atanan slot icin duvar-saati hizali yayin (manifest + shard[slot]).
// source Some ise blok = H.264 chunk[seq mod N] (gercek video); None ise sentetik.
fn attach_slot_stream(
    dc: Arc<RTCDataChannel>,
    id: Arc<Identity>,
    slot: usize,
    source: Option<Arc<Vec<Vec<u8>>>>,
) {
    let dcx = dc.clone();
    dc.on_open(Box::new(move || {
        Box::pin(async move {
            let fec = Fec::new(DATA, PARITY);
            loop {
                let now = now_ms();
                let seq = now / BLOCK_MS;
                let block = match &source {
                    Some(chunks) => chunks[(seq as usize) % chunks.len()].clone(),
                    None => produce(seq),
                };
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
                    return;
                }
                let shard = Shard {
                    stream_id: [7; 16],
                    block_seq: seq,
                    layer: 0,
                    idx: slot as u8,
                    is_parity: slot >= DATA,
                    payload: shards[slot].clone(),
                };
                let mut sf = vec![1u8];
                sf.extend_from_slice(&shard.encode());
                let _ = dcx.send(&Bytes::from(sf)).await;
                let ms = BLOCK_MS - (now_ms() % BLOCK_MS);
                sleep(Duration::from_millis(ms.max(1))).await;
            }
        })
    }));
}

// izleyici paylasilan durumu
#[derive(Clone)]
struct VS {
    assembler: Arc<Mutex<ViewerAssembler>>,
    mm: Arc<Mutex<Option<MeshManager>>>,
    slot_of: Arc<Mutex<HashMap<String, usize>>>,
    handled: Arc<Mutex<HashSet<String>>>,
    repairs: Arc<AtomicU64>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let role = arg(&args, "--role").unwrap_or_default();
    let tracker = arg(&args, "--tracker").unwrap_or_else(|| "127.0.0.1:7000".into());

    let mut sopt = None;
    for _ in 0..10 {
        if let Ok(s) = TcpStream::connect(&tracker).await {
            sopt = Some(s);
            break;
        }
        sleep(Duration::from_millis(300)).await;
    }
    let (rd, mut wr) = sopt.ok_or("tracker'a baglanilamadi")?.into_split();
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

    if role == "parent" {
        let id = Arc::new(Identity::from_seed(&SEED));
        let channel = id.channel_slug();
        let node = arg(&args, "--node").unwrap_or_else(|| Identity::generate().channel_slug());
        println!("CHANNEL={}", channel);
        println!("parent {} hazir", node);
        let source: Option<Arc<Vec<Vec<u8>>>> = arg(&args, "--source").map(|path| {
            let data = std::fs::read(&path).expect("kaynak okunamadi");
            let bs: usize = arg(&args, "--block").and_then(|s| s.parse().ok()).unwrap_or(2048);
            let chunks: Vec<Vec<u8>> = data.chunks(bs).map(|c| c.to_vec()).collect();
            println!("parent {}: kaynak {} bayt -> {} chunk (x{})", node, data.len(), chunks.len(), bs);
            Arc::new(chunks)
        });
        let _ = tx.send(to_line(Msg {
            typ: "publish".into(),
            role: Some("broadcaster".into()),
            channel: Some(channel.clone()),
            peer_id: Some(node.clone()),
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
                    let slot = data["slot"].as_u64().unwrap_or(0) as usize;
                    let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
                    let dc = p.create_data_channel("media", None).await?;
                    attach_slot_stream(dc, id.clone(), slot, source.clone());
                    let offer = p.create_offer(None).await?;
                    let mut g = p.gathering_complete_promise().await;
                    p.set_local_description(offer).await?;
                    let _ = g.recv().await;
                    let ld = p.local_description().await.ok_or("no ld")?;
                    println!("parent {}: slot {} istendi, yayin akacak", node, slot);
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
                    }
                }
                _ => {}
            }
        }
        return Ok(());
    }

    if role == "source" {
        // Tek kaynak: ekrani canli yakalar (stdin), FEC+imzalar, TUM relay'lere yayar.
        let id = Arc::new(Identity::from_seed(&SEED));
        println!("CHANNEL={}", id.channel_slug());
        let node = arg(&args, "--node").unwrap_or_else(|| "src".into());
        let block_size: usize = arg(&args, "--block").and_then(|s| s.parse().ok()).unwrap_or(4096);
        let want_relays: usize = arg(&args, "--relays").and_then(|s| s.parse().ok()).unwrap_or(4);
        let raw_path = arg(&args, "--raw"); // yuttugu ham akisi tee'le (karsilastirma icin)
        eprintln!("source {} hazir ({} relay bekleniyor)", node, want_relays);
        // hello (KANAL YOK) -> peerId ile erisilir ama viewer'in aday listesinde gorunmez
        let _ = tx.send(to_line(Msg {
            typ: "hello".into(),
            role: Some("source".into()),
            peer_id: Some(node.clone()),
            ..Default::default()
        }));

        let relay_dcs: Arc<Mutex<Vec<Arc<RTCDataChannel>>>> = Arc::new(Mutex::new(Vec::new()));
        let ready = Arc::new(AtomicUsize::new(0));

        // stdin okuyucu (blocking OS thread): yeterli relay baglaninca yakalamayi oku+cerceve
        let (btx, mut brx) = mpsc::unbounded_channel::<Vec<Vec<u8>>>();
        {
            let id = id.clone();
            let ready = ready.clone();
            let raw_path = raw_path.clone();
            std::thread::spawn(move || {
                while ready.load(Ordering::Relaxed) < want_relays {
                    std::thread::sleep(Duration::from_millis(150));
                }
                std::thread::sleep(Duration::from_millis(1500)); // izleyici relay'lere baglansin
                eprintln!("source: yakalama akisi basliyor");
                let mut raw_file = raw_path.as_ref().map(|p| std::fs::File::create(p).expect("raw"));
                let fec = Fec::new(DATA, PARITY);
                let stdin = std::io::stdin();
                let mut lock = stdin.lock();
                let mut buf = vec![0u8; 65536];
                let mut acc: Vec<u8> = Vec::new();
                let mut seq: u64 = 0;
                loop {
                    let n = lock.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    if let Some(f) = raw_file.as_mut() {
                        let _ = f.write_all(&buf[..n]);
                    }
                    acc.extend_from_slice(&buf[..n]);
                    while acc.len() >= block_size {
                        let block: Vec<u8> = acc.drain(..block_size).collect();
                        if btx.send(build_frames(&fec, &id, seq, &block)).is_err() {
                            return;
                        }
                        seq += 1;
                    }
                }
                if !acc.is_empty() {
                    let _ = btx.send(build_frames(&fec, &id, seq, &acc));
                }
                eprintln!("source: yakalama bitti");
            });
        }

        // yayin: cerceveleri tum bagli relay DC'lerine gonder
        {
            let relay_dcs = relay_dcs.clone();
            tokio::spawn(async move {
                while let Some(frames) = brx.recv().await {
                    let dcs = relay_dcs.lock().unwrap().clone();
                    for dc in &dcs {
                        for f in &frames {
                            let _ = dc.send(&Bytes::from(f.clone())).await;
                        }
                    }
                }
                sleep(Duration::from_secs(3)).await;
                std::process::exit(0);
            });
        }

        // relay want'larini karsila (source = producer, relay = consumer)
        let mut pcs: HashMap<String, Arc<RTCPeerConnection>> = HashMap::new();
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
                "want" => {
                    let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
                    let dc = p.create_data_channel("media", None).await?;
                    {
                        let relay_dcs = relay_dcs.clone();
                        let ready = ready.clone();
                        let dcx = dc.clone();
                        dc.on_open(Box::new(move || {
                            let relay_dcs = relay_dcs.clone();
                            let ready = ready.clone();
                            let dcx = dcx.clone();
                            Box::pin(async move {
                                relay_dcs.lock().unwrap().push(dcx);
                                ready.fetch_add(1, Ordering::Relaxed);
                            })
                        }));
                    }
                    let offer = p.create_offer(None).await?;
                    let mut g = p.gathering_complete_promise().await;
                    p.set_local_description(offer).await?;
                    let _ = g.recv().await;
                    let ld = p.local_description().await.ok_or("no ld")?;
                    let _ = tx.send(to_line(Msg {
                        typ: "signal".into(),
                        to: Some(from.clone()),
                        data: Some(json!({"kind":"offer","sdp":ld.sdp})),
                        ..Default::default()
                    }));
                    pcs.insert(from, p);
                }
                "answer" => {
                    if let Some(p) = pcs.get(&from) {
                        let sdp = data["sdp"].as_str().unwrap_or("").to_string();
                        p.set_remote_description(RTCSessionDescription::answer(sdp)?).await?;
                    }
                }
                _ => {}
            }
        }
        return Ok(());
    }

    if role == "relay" {
        // Kopru: source'tan full blok alir, izleyiciye atanan SLOT'un shard'ini forward eder.
        let id = Identity::from_seed(&SEED);
        let channel = id.channel_slug();
        let node = arg(&args, "--node").unwrap_or_else(|| Identity::generate().channel_slug());
        let source_id = arg(&args, "--source-id").unwrap_or_else(|| "src".into());
        eprintln!("relay {} hazir (source {})", node, source_id);
        // tracker'a KANAL uyesi olarak kaydol (izleyici bulur)
        let _ = tx.send(to_line(Msg {
            typ: "publish".into(),
            role: Some("relay".into()),
            channel: Some(channel.clone()),
            peer_id: Some(node.clone()),
            ..Default::default()
        }));
        // NOT: source'a baglanmayi izleyici want'ini aldiktan SONRA yapiyoruz ki source'un
        // `ready` sayaci izleyiciye de bagli (tam kopru) relay'leri saysin -> yarissiz.
        let viewer_dc: Arc<Mutex<Option<Arc<RTCDataChannel>>>> = Arc::new(Mutex::new(None));
        let slot: Arc<Mutex<Option<usize>>> = Arc::new(Mutex::new(None));
        let mut src_pc: Option<Arc<RTCPeerConnection>> = None;
        let mut viewer_pc: Option<Arc<RTCPeerConnection>> = None;
        let mut src_requested = false;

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
                "offer" => {
                    // source'un teklifi: full blogu al -> slot'u izleyiciye cut-through forward et
                    let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
                    {
                        let vdc = viewer_dc.clone();
                        let sl = slot.clone();
                        p.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
                            let vdc = vdc.clone();
                            let sl = sl.clone();
                            Box::pin(async move {
                                dc.on_message(Box::new(move |m: DataChannelMessage| {
                                    let vdc = vdc.clone();
                                    let sl = sl.clone();
                                    Box::pin(async move {
                                        if m.data.is_empty() {
                                            return;
                                        }
                                        let kind = m.data[0];
                                        let vd = vdc.lock().unwrap().clone();
                                        let s = *sl.lock().unwrap();
                                        if let (Some(vd), Some(s)) = (vd, s) {
                                            // manifest (kind0) her zaman; shard (kind1) yalniz kendi slot'u
                                            let fwd = kind == 0
                                                || (kind == 1 && m.data.len() > 26 && m.data[26] as usize == s);
                                            if fwd {
                                                let _ = vd.send(&m.data).await;
                                            }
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
                    src_pc = Some(p);
                }
                "want" => {
                    // izleyicinin istegi: slot'u kaydet, izleyiciye DC ac (producer)
                    let s = data["slot"].as_u64().unwrap_or(0) as usize;
                    *slot.lock().unwrap() = Some(s);
                    let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);
                    let dc = p.create_data_channel("media", None).await?;
                    *viewer_dc.lock().unwrap() = Some(dc.clone());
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
                    viewer_pc = Some(p);
                    // izleyiciye baglandik; artik source'tan full blok iste (tam kopru -> yarissiz)
                    if !src_requested {
                        src_requested = true;
                        let _ = tx.send(to_line(Msg {
                            typ: "signal".into(),
                            to: Some(source_id.clone()),
                            data: Some(json!({"kind":"want"})),
                            ..Default::default()
                        }));
                    }
                }
                "answer" => {
                    if let Some(p) = &viewer_pc {
                        let sdp = data["sdp"].as_str().unwrap_or("").to_string();
                        p.set_remote_description(RTCSessionDescription::answer(sdp)?).await?;
                    }
                }
                _ => {}
            }
        }
        let _ = src_pc;
        return Ok(());
    }

    // ---------------- IZLEYICI ----------------
    let channel = arg(&args, "--channel").ok_or("izleyici --channel <slug> ister")?;
    let pubkey = verifying_key_from_slug(&channel).ok_or("gecersiz kanal slug")?;
    let viewer_id = Identity::generate().channel_slug();
    let k = DATA + PARITY;
    // video modu: --out <dosya> --chunks N -> kurtarilan bloklardan H.264 yeniden kurulur
    let out_path = arg(&args, "--out");
    let n_chunks: usize = arg(&args, "--chunks").and_then(|s| s.parse().ok()).unwrap_or(0);
    let live = arg(&args, "--live").is_some(); // canli: bloklari seq sirasinda dogrusal birlestir
    let run_secs: u64 = arg(&args, "--secs").and_then(|s| s.parse().ok()).unwrap_or(RUN_SECS);

    let vs = VS {
        assembler: Arc::new(Mutex::new(ViewerAssembler::new(Fec::new(DATA, PARITY), pubkey))),
        mm: Arc::new(Mutex::new(None)),
        slot_of: Arc::new(Mutex::new(HashMap::new())),
        handled: Arc::new(Mutex::new(HashSet::new())),
        repairs: Arc::new(AtomicU64::new(0)),
    };
    if out_path.is_some() {
        vs.assembler.lock().unwrap().keep_output(); // video: kurtarilan bloklari sakla
    }
    let initialized = Arc::new(AtomicBool::new(false));

    // sonuc degerlendirici: RUN_SECS sonra sureklilik + repair (+ video modu dosya kurma)
    {
        let vs = vs.clone();
        let out_path = out_path.clone();
        tokio::spawn(async move {
            sleep(Duration::from_secs(run_secs)).await;
            let mut a = vs.assembler.lock().unwrap();
            let range = if a.max_seq >= a.min_seq && a.min_seq != u64::MAX {
                a.max_seq - a.min_seq + 1
            } else {
                0
            };
            let cont = if range > 0 { a.recovered as f64 / range as f64 * 100.0 } else { 0.0 };
            let reps = vs.repairs.load(Ordering::Relaxed);
            let vf = a.verify_fail;
            println!(
                "\nizleyici: {} blok, aralik {}, sureklilik %{:.1}, repair {}, dogrulama hatasi {}",
                a.recovered, range, cont, reps, vf
            );
            let pass = if let Some(out) = &out_path {
                let map = a.take_output();
                if live {
                    // CANLI akis: bloklari seq sirasinda dogrusal birlestir
                    if map.is_empty() {
                        println!("video(canli): hic blok yok");
                        false
                    } else {
                        let min = *map.keys().min().unwrap();
                        let max = *map.keys().max().unwrap();
                        let mut out_bytes = Vec::new();
                        let mut missing = 0u64;
                        for s in min..=max {
                            match map.get(&s) {
                                Some(b) => out_bytes.extend_from_slice(b),
                                None => missing += 1,
                            }
                        }
                        let _ = std::fs::write(out, &out_bytes);
                        println!(
                            "video(canli): min_seq {}, {} blok [{}..{}], eksik {}, {} bayt",
                            min, map.len(), min, max, missing, out_bytes.len()
                        );
                        println!("MINSEQ={}", min);
                        missing == 0 && vf == 0 && map.len() >= 20
                    }
                } else {
                    // DONGUSEL dosya: chunk[seq mod N]
                    let n = n_chunks.max(1);
                    let mut chunks: Vec<Option<Vec<u8>>> = vec![None; n];
                    for (seq, bytes) in map {
                        let idx = (seq as usize) % n;
                        if idx < chunks.len() {
                            chunks[idx] = Some(bytes);
                        }
                    }
                    let got = chunks.iter().filter(|c| c.is_some()).count();
                    let mut out_bytes = Vec::new();
                    for c in &chunks {
                        if let Some(b) = c {
                            out_bytes.extend_from_slice(b);
                        }
                    }
                    let _ = std::fs::write(out, &out_bytes);
                    println!("video: {}/{} chunk kuruldu, {} bayt -> {}", got, n_chunks, out_bytes.len(), out);
                    got == n_chunks && vf == 0 && reps >= 2
                }
            } else {
                cont >= 95.0 && vf == 0 && reps >= 2
            };
            println!("SONUC: {}", if pass { "PASS" } else { "FAIL" });
            std::process::exit(if pass { 0 } else { 1 });
        });
    }

    let send_watch = || {
        let _ = tx.send(to_line(Msg {
            typ: "watch".into(),
            role: Some("viewer".into()),
            channel: Some(channel.clone()),
            peer_id: Some(viewer_id.clone()),
            ..Default::default()
        }));
    };
    send_watch();

    let mut pcs: Vec<Arc<RTCPeerConnection>> = Vec::new();
    while let Some(line) = lines.next_line().await? {
        let msg: Msg = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(_) => continue,
        };
        match msg.typ.as_str() {
            "parents" => {
                if initialized.load(Ordering::Relaxed) {
                    continue;
                }
                let mut cands: Vec<String> =
                    msg.candidates.unwrap_or_default().into_iter().map(|c| c.peer_id).collect();
                if cands.len() < k {
                    sleep(Duration::from_millis(400)).await;
                    send_watch();
                    continue;
                }
                cands.sort();
                let active: Vec<String> = cands[..k].to_vec();
                let spares: Vec<String> = cands[k..].to_vec();
                {
                    let mut so = vs.slot_of.lock().unwrap();
                    for (slot, p) in active.iter().enumerate() {
                        so.insert(p.clone(), slot);
                    }
                }
                *vs.mm.lock().unwrap() = Some(MeshManager::new(active.clone(), spares.clone()));
                initialized.store(true, Ordering::Relaxed);
                println!(
                    "izleyici: {} aktif parent (slot 0..{}), {} yedek",
                    active.len(),
                    k - 1,
                    spares.len()
                );
                for (slot, p) in active.iter().enumerate() {
                    let _ = tx.send(to_line(Msg {
                        typ: "signal".into(),
                        to: Some(p.clone()),
                        data: Some(json!({"kind":"want","slot":slot})),
                        ..Default::default()
                    }));
                }
            }
            "signal" => {
                let from = msg.from.clone().unwrap_or_default();
                let data = msg.data.clone().unwrap_or(Value::Null);
                if data["kind"].as_str() != Some("offer") {
                    continue;
                }
                let p = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await?);

                // baglanti-durumu -> parent dusunce repair
                {
                    let vs = vs.clone();
                    let tx2 = tx.clone();
                    let parent = from.clone();
                    p.on_peer_connection_state_change(Box::new(move |s: RTCPeerConnectionState| {
                        let vs = vs.clone();
                        let tx2 = tx2.clone();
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
                            {
                                let mut h = vs.handled.lock().unwrap();
                                if h.contains(&parent) {
                                    return;
                                }
                                h.insert(parent.clone());
                            }
                            let slot = match vs.slot_of.lock().unwrap().get(&parent).copied() {
                                Some(s) => s,
                                None => return,
                            };
                            let spare = {
                                let mut guard = vs.mm.lock().unwrap();
                                match guard.as_mut() {
                                    Some(mm) => {
                                        mm.mark_slot_dead(slot);
                                        mm.repair(slot)
                                    }
                                    None => None,
                                }
                            };
                            if let Some(q) = spare {
                                vs.slot_of.lock().unwrap().insert(q.clone(), slot);
                                vs.repairs.fetch_add(1, Ordering::Relaxed);
                                eprintln!(
                                    "izleyici: parent {} (slot {}) dustu ({:?}) -> yedek {} terfi",
                                    parent, slot, s, q
                                );
                                let _ = tx2.send(to_line(Msg {
                                    typ: "signal".into(),
                                    to: Some(q),
                                    data: Some(json!({"kind":"want","slot":slot})),
                                    ..Default::default()
                                }));
                            } else {
                                eprintln!("izleyici: parent {} dustu, yedek yok!", parent);
                            }
                        })
                    }));
                }

                // gelen shard/manifest -> motor
                {
                    let asm = vs.assembler.clone();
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
                pcs.push(p);
            }
            _ => {}
        }
    }
    drop(pcs);
    Ok(())
}
