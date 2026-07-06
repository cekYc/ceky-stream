/*
 * ADIM 2 - WebRTC RELAY SPIKE
 * ===========================
 * Tez: "Bir parent dusunce multi-parent + FEC donmayi onler; tek-parent onleyemez."
 *
 * Topoloji:  KAYNAK --(k DataChannel)--> k RELAY --(k DataChannel)--> IZLEYICI
 * Tasima:    gercek WebRTC (node-datachannel), tamamen yerel, loopback signaling.
 * FEC:       her blok = m veri parcasi + (k-m) parite (XOR). Izleyici herhangi m
 *            parca ile blogu yeniden insa eder ve BAYT BAYT dogrular.
 * Test:      yayinin ortasinda 1 relay oldurulur. Sureklilik (donma) olculur.
 *
 * Iki kol:
 *   A) tek-parent  : k=1, m=1, FEC yok  -> relay olunce her sey kaybolur.
 *   B) multi-parent: k=4, m=3, XOR parite -> 1 relay olse de m=3/4 ile insa eder.
 */
const ndc = require('node-datachannel');

const BLOCKS    = 300;      // toplam blok
const RATE_HZ   = 30;       // blok/sn  (300 blok = 10 sn yayin)
const KILL_AT   = 150;      // bu blokta bir relay'i oldur (~5. sn)
const PAYLOAD   = 16;       // bayt / veri parcasi

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---- loopback signaling: iki in-process PeerConnection'i birbirine bagla ----
function wireSignaling(a, b) {
  a.onLocalDescription((sdp, type) => b.setRemoteDescription(sdp, type));
  a.onLocalCandidate((cand, mid) => b.addRemoteCandidate(cand, mid));
  b.onLocalDescription((sdp, type) => a.setRemoteDescription(sdp, type));
  b.onLocalCandidate((cand, mid) => a.addRemoteCandidate(cand, mid));
}

// offerer DC acar, answerer onDataChannel ile alir; iki uc da open olunca resolve.
function connect(offererName, answererName, label) {
  const off = new ndc.PeerConnection(offererName, { iceServers: [] });
  const ans = new ndc.PeerConnection(answererName, { iceServers: [] });
  wireSignaling(off, ans);
  return new Promise((resolve) => {
    let sendDC, recvDC, opened = 0;
    const done = () => { if (++opened === 2) resolve({ off, ans, sendDC, recvDC }); };
    sendDC = off.createDataChannel(label);
    sendDC.onOpen(done);
    ans.onDataChannel((dc) => { recvDC = dc; dc.onOpen ? (dc.isOpen() ? done() : dc.onOpen(done)) : done(); });
  });
}

// ---- deterministik veri parcasi (izleyici dogrulayabilsin diye) ----
function dataPayload(block, idx) {
  const buf = Buffer.alloc(PAYLOAD);
  buf.writeUInt32BE(block * 100 + idx, 0);          // global seq
  for (let i = 4; i < PAYLOAD; i++) buf[i] = (block * 31 + idx * 7 + i) & 0xff;
  return buf;
}
function xorAll(buffers) {
  const out = Buffer.alloc(PAYLOAD);
  for (const b of buffers) for (let i = 0; i < PAYLOAD; i++) out[i] ^= b[i];
  return out;
}
// kare: [u32 block][u8 piece][u8 isParity][payload]
function frame(block, piece, isParity, payload) {
  const h = Buffer.alloc(6);
  h.writeUInt32BE(block, 0); h.writeUInt8(piece, 4); h.writeUInt8(isParity ? 1 : 0, 5);
  return Buffer.concat([h, payload]);
}
function parse(buf) {
  return { block: buf.readUInt32BE(0), piece: buf.readUInt8(4),
           isParity: buf.readUInt8(5) === 1, payload: buf.subarray(6) };
}

async function runArm({ name, k, m }) {
  // --- topolojiyi kur: kaynak->relay (k), relay->izleyici (k) ---
  const srcLinks = [];   // kaynagin her relay'e gonderdigi DC
  const relays = [];     // { srcConn, viewerConn, alive }
  const received = new Map();   // block -> Map(piece -> {isParity, payload})
  let dead = false;

  for (let i = 0; i < k; i++) {
    const s2r = await connect(`src${i}`, `relay${i}-in`, `s2r-${i}`);   // kaynak -> relay
    const r2v = await connect(`relay${i}-out`, `viewer-in${i}`, `r2v-${i}`); // relay -> izleyici
    srcLinks.push(s2r.sendDC);
    const relay = { i, s2r, r2v, alive: true };
    relays.push(relay);

    // relay: kaynaktan gelen parcayi izleyiciye forward et
    s2r.recvDC.onMessage((msg) => {
      if (!relay.alive) return;
      const b = Buffer.isBuffer(msg) ? msg : Buffer.from(msg);
      try { r2v.sendDC.sendMessageBinary(b); } catch (_) {}
    });

    // izleyici: parcayi topla
    r2v.recvDC.onMessage((msg) => {
      const b = Buffer.isBuffer(msg) ? msg : Buffer.from(msg);
      const p = parse(b);
      if (!received.has(p.block)) received.set(p.block, new Map());
      received.get(p.block).set(p.piece, { isParity: p.isParity, payload: Buffer.from(p.payload) });
    });
  }

  // --- yayini ak: her blok icin m veri + (k-m) parite uret, parca i -> relay i ---
  for (let block = 0; block < BLOCKS; block++) {
    if (block === KILL_AT && !dead) {           // yayinin ortasinda 1 relay'i oldur
      dead = true;
      relays[0].alive = false;
      relays[0].s2r.off.close(); relays[0].s2r.ans.close();
      relays[0].r2v.off.close(); relays[0].r2v.ans.close();
    }
    const data = [];
    for (let j = 0; j < m; j++) data.push(dataPayload(block, j));
    const parity = (k > m) ? xorAll(data) : null;

    for (let piece = 0; piece < k; piece++) {
      if (!relays[piece].alive) continue;       // olu relay'e gonderme
      const isParity = piece >= m;
      const payload = isParity ? parity : data[piece];
      try { srcLinks[piece].sendMessageBinary(frame(block, piece, isParity, payload)); } catch (_) {}
    }
    await sleep(1000 / RATE_HZ);
  }

  await sleep(600);   // son parcalar drenajli gelsin

  // --- izleyici tarafinda blok blok yeniden insa + dogrulama ---
  let recovered = 0, frozen = 0, verifyFail = 0;
  for (let block = 0; block < BLOCKS; block++) {
    const got = received.get(block) || new Map();
    const dataPieces = new Map();   // idx -> payload
    let parity = null;
    for (const [piece, v] of got) {
      if (v.isParity) parity = v.payload; else dataPieces.set(piece, v.payload);
    }
    const missing = [];
    for (let j = 0; j < m; j++) if (!dataPieces.has(j)) missing.push(j);

    let ok = false;
    if (missing.length === 0) ok = true;                       // tum veri zaten geldi
    else if (missing.length === 1 && parity) {                 // XOR parite ile 1 kayip kurtar
      const present = [];
      for (let j = 0; j < m; j++) if (j !== missing[0]) present.push(dataPieces.get(j));
      const rec = xorAll([parity, ...present]);
      dataPieces.set(missing[0], rec);
      ok = true;
    }
    if (ok) {
      let good = true;                                          // BAYT BAYT dogrula
      for (let j = 0; j < m; j++) if (!dataPieces.get(j).equals(dataPayload(block, j))) good = false;
      if (good) recovered++; else { verifyFail++; }
    } else {
      frozen++;
    }
  }

  // temizle
  for (const r of relays) { try { r.s2r.off.close(); r.s2r.ans.close(); r.r2v.off.close(); r.r2v.ans.close(); } catch (_) {} }

  const continuity = (recovered / BLOCKS) * 100;
  const freezeSec = frozen / RATE_HZ;
  return { name, k, m, recovered, frozen, verifyFail, continuity, freezeSec };
}

(async () => {
  console.log('='.repeat(70));
  console.log('  WebRTC RELAY SPIKE - gercek DataChannel uzerinde churn testi');
  console.log(`  ${BLOCKS} blok @ ${RATE_HZ}Hz, blok ${KILL_AT}'de 1 relay olduruluyor`);
  console.log('='.repeat(70));

  const arms = [
    { name: 'A) tek-parent (FEC yok)', k: 1, m: 1 },
    { name: 'B) multi-parent FEC',     k: 4, m: 3 },
  ];
  const results = [];
  for (const a of arms) {
    process.stdout.write(`\n  calisiyor: ${a.name} (k=${a.k}, m=${a.m}) ...\n`);
    results.push(await runArm(a));
  }

  console.log('\n' + '-'.repeat(70));
  console.log(`  ${'kol'.padEnd(26)} ${'insa'.padStart(6)} ${'donuk'.padStart(6)} ${'sureklilik'.padStart(11)} ${'donma'.padStart(8)}`);
  console.log('  ' + '-'.repeat(64));
  for (const r of results) {
    console.log(`  ${r.name.padEnd(26)} ${String(r.recovered).padStart(6)} ${String(r.frozen).padStart(6)} ` +
                `${(r.continuity.toFixed(1) + '%').padStart(11)} ${(r.freezeSec.toFixed(1) + 's').padStart(8)}` +
                (r.verifyFail ? `  [!] ${r.verifyFail} dogrulama hatasi` : ''));
  }
  console.log('-'.repeat(70));
  const a = results[0], b = results[1];
  console.log(`\n  SONUC: tek relay olunce ->`);
  console.log(`    tek-parent  : ${a.freezeSec.toFixed(1)}s donma (sureklilik %${a.continuity.toFixed(0)})`);
  console.log(`    multi+FEC   : ${b.freezeSec.toFixed(1)}s donma (sureklilik %${b.continuity.toFixed(0)})`);
  console.log(`    -> FEC, %33 bant fazlasiyla donmayi ${a.frozen > 0 ? (a.frozen / Math.max(1, b.frozen)).toFixed(0) + 'x azaltti' : 'onledi'}.`);
  console.log(`       (izleyici kurtarilan bloklari BAYT BAYT dogruladi - gercek FEC insasi)`);

  ndc.cleanup();
  await sleep(200);
  process.exit(0);
})();
