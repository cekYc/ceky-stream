/*
 * ADIM 2(a) - NAT TIPI SINIFLANDIRICI (gercek STUN, bagimsiz)
 * ==========================================================
 * "Sunucusuz" hayalini sinayan tek olcum: BU agin NAT'i hole-punching'e
 * uygun mu (cone) yoksa onu kiran symmetric mi (TURN zorunlu)?
 *
 * Yontem (RFC 5780 mapping-behavior testi):
 *   TEK yerel UDP soketinden BIRDEN COK farkli STUN sunucusuna binding
 *   request yolla, donen public mapping'leri karsilastir.
 *     - hepsi ayni  ip:port  -> Endpoint-Independent Mapping = CONE  -> P2P direkt
 *     - sunucuya gore farkli  -> SYMMETRIC NAT                       -> TURN sart
 *     - mapping == yerel ip   -> NAT YOK (acik internet)
 *     - hic yanit yok         -> UDP BLOKLU (firewall)               -> TURN/TCP sart
 */
const dgram = require('dgram');
const dns = require('dns').promises;
const os = require('os');
const crypto = require('crypto');

const SERVERS = [
  ['stun.l.google.com', 19302],
  ['stun1.l.google.com', 19302],
  ['stun.cloudflare.com', 3478],
  ['global.stun.twilio.com', 3478],
  ['stun.nextcloud.com', 443],
];

function buildRequest(tid) {
  const m = Buffer.alloc(20);
  m.writeUInt16BE(0x0001, 0);          // Binding Request
  m.writeUInt16BE(0x0000, 2);          // length 0
  m.writeUInt32BE(0x2112A442, 4);      // magic cookie
  tid.copy(m, 8);
  return m;
}

function parseMapped(m) {
  let off = 20;
  while (off + 4 <= m.length) {
    const type = m.readUInt16BE(off), len = m.readUInt16BE(off + 2);
    const val = off + 4;
    if (type === 0x0020 && m.length >= val + 8) {          // XOR-MAPPED-ADDRESS
      const port = m.readUInt16BE(val + 2) ^ 0x2112;
      const ip = [m[val+4]^0x21, m[val+5]^0x12, m[val+6]^0xA4, m[val+7]^0x42].join('.');
      return `${ip}:${port}`;
    }
    if (type === 0x0001 && m.length >= val + 8) {          // MAPPED-ADDRESS (eski)
      const port = m.readUInt16BE(val + 2);
      const ip = [m[val+4], m[val+5], m[val+6], m[val+7]].join('.');
      return `${ip}:${port}`;
    }
    off = val + len + ((4 - (len % 4)) % 4);
  }
  return null;
}

function localIPv4() {
  for (const list of Object.values(os.networkInterfaces()))
    for (const i of list) if (i.family === 'IPv4' && !i.internal) return i.address;
  return '127.0.0.1';
}

// tek soketten tum sunuculara sor; yaniti transaction-id ile esle
async function query(sock, ip, port, tid) {
  return new Promise((resolve) => {
    const started = Date.now();
    let tries = 0;
    const send = () => { tries++; try { sock.send(buildRequest(tid), port, ip); } catch (_) {} };
    const handler = (msg) => {
      if (!msg.subarray(8, 20).equals(tid)) return;          // baska sorgunun yaniti
      sock.removeListener('message', handler);
      clearInterval(rt); clearTimeout(to);
      resolve({ mapped: parseMapped(msg), rtt: Date.now() - started });
    };
    sock.on('message', handler);
    send();
    const rt = setInterval(() => { if (tries < 3) send(); }, 1200);   // UDP kaybina karsi tekrar
    const to = setTimeout(() => {
      sock.removeListener('message', handler); clearInterval(rt);
      resolve({ mapped: null, rtt: null });
    }, 5000);
  });
}

(async () => {
  console.log('='.repeat(70));
  console.log('  NAT TIPI SINIFLANDIRICI - gercek STUN mapping-behavior testi');
  console.log('='.repeat(70));

  const sock = dgram.createSocket('udp4');
  await new Promise((r) => sock.bind(0, r));
  const localPort = sock.address().port;
  const localIP = localIPv4();
  console.log(`  yerel adres: ${localIP}:${localPort}  (tek soket, sabit yerel port)\n`);

  // sunuculari coz, server IP'sine gore tekille (anycast ayni IP'yi gizlemesin)
  const resolved = [];
  for (const [host, port] of SERVERS) {
    try {
      const { address } = await dns.lookup(host, { family: 4 });
      if (!resolved.some((r) => r.address === address)) resolved.push({ host, port, address });
    } catch (_) {}
  }

  console.log(`  ${'STUN sunucusu'.padEnd(26)} ${'sunucu IP'.padEnd(16)} ${'public mapping'.padEnd(22)} ${'RTT'}`);
  console.log('  ' + '-'.repeat(66));

  const mappings = [];
  for (const s of resolved) {
    const tid = crypto.randomBytes(12);
    const { mapped, rtt } = await query(sock, s.address, s.port, tid);
    console.log(`  ${s.host.padEnd(26)} ${s.address.padEnd(16)} ` +
                `${(mapped || 'YANIT YOK').padEnd(22)} ${rtt != null ? rtt + 'ms' : '-'}`);
    if (mapped) mappings.push(mapped);
  }
  sock.close();

  // --- CGNAT / cift-NAT tespiti: public mapping IP'si gercekten public mi? ---
  const inRange = (ip, a, b2lo, b2hi) => {
    const o = ip.split('.').map(Number);
    return o[0] === a && (b2hi === undefined ? true : o[1] >= b2lo && o[1] <= b2hi);
  };
  const isCgnat = (ip) => inRange(ip, 100, 64, 127);                 // 100.64.0.0/10
  const isPrivate = (ip) => inRange(ip, 10) || (ip.startsWith('192.168.')) ||
                            inRange(ip, 172, 16, 31);
  const mappedIP = mappings[0] ? mappings[0].split(':')[0] : null;
  const carrierLayer = mappedIP && (isCgnat(mappedIP) || isPrivate(mappedIP));
  if (mappedIP) {
    console.log(`\n  public mapping IP: ${mappedIP} -> ` +
      (isCgnat(mappedIP) ? 'CGNAT araligi (100.64/10) - operator katmani!'
       : isPrivate(mappedIP) ? 'ozel aralik - cift NAT!'
       : 'gercek public IP (operator NAT katmani yok)'));
  }

  // --- siniflandir ---
  console.log('\n' + '-'.repeat(70));
  const unique = [...new Set(mappings)];
  let verdict, detail, needsTurn;

  if (mappings.length === 0) {
    verdict = 'UDP BLOKLU';
    detail = 'Hicbir STUN sunucusu yanitlamadi -> firewall UDP\'yi kesiyor.';
    needsTurn = true;
  } else if (mappings.some((m) => m.split(':')[0] === localIP)) {
    verdict = 'NAT YOK (acik internet)';
    detail = 'Public mapping yerel IP ile ayni -> dogrudan eriselebilir, ideal.';
    needsTurn = false;
  } else if (unique.length === 1) {
    verdict = 'CONE (Endpoint-Independent Mapping)';
    detail = `Tum sunuculara ayni dis port (${unique[0]}) -> mapping hedeften bagimsiz.`;
    needsTurn = false;
    if (carrierLayer) {                                   // cone ama operator NAT'i arkasinda
      verdict += ' + CGNAT/cift-NAT';
      detail += ' ANCAK operator NAT katmani var -> delme basarisi duser, sik sik TURN gerekir.';
      needsTurn = true;
    }
  } else {
    const ports = mappings.map((m) => m.split(':')[1]);
    verdict = 'SYMMETRIC NAT';
    detail = `Dis port hedefe gore degisiyor (${[...new Set(ports)].join(', ')}) -> mapping hedefe bagimli.`;
    needsTurn = true;
  }

  console.log(`  NAT TIPI: ${verdict}`);
  console.log(`  ${detail}`);
  console.log('-'.repeat(70));
  console.log(`\n  Hole-punching (dogrudan P2P): ${needsTurn ? 'CALISMAZ' : 'CALISIR'}`);
  console.log(`  Bu izleyici icin TURN relay:  ${needsTurn ? 'ZORUNLU (sunucu trafigi)' : 'gerekmez (yuk peer\'da)'}`);
  console.log(`\n  -> Fizibilite baglami: nufusun symmetric+CGNAT+UDP-bloklu kismi`);
  console.log(`     dogrudan bu sekilde TURN faturasina doner. Tek makine bu oranin`);
  console.log(`     populasyon dagilimini veremez; ama mimarinin TURN\'u gun-1`);
  console.log(`     varsaymasi gerektigini bu tekil olcum bile dogruluyor.`);
  process.exit(0);
})();
