const dgram = require('dgram');
function probe(host, port) {
  return new Promise((res) => {
    const sock = dgram.createSocket('udp4');
    const tid = require('crypto').randomBytes(12);
    const msg = Buffer.alloc(20);
    msg.writeUInt16BE(0x0001, 0); msg.writeUInt16BE(0x0000, 2);
    msg.writeUInt32BE(0x2112A442, 4); tid.copy(msg, 8);
    const t = setTimeout(() => { sock.close(); res(`${host}: TIMEOUT (UDP bloklu olabilir)`); }, 4000);
    sock.on('message', (m) => {
      clearTimeout(t);
      // XOR-MAPPED-ADDRESS ara (0x0020)
      let off = 20;
      let out = `${host}: yanit alindi`;
      while (off + 4 <= m.length) {
        const type = m.readUInt16BE(off), len = m.readUInt16BE(off + 2);
        if (type === 0x0020) {
          const port = m.readUInt16BE(off + 6) ^ 0x2112;
          const ip = [m[off+8]^0x21, m[off+9]^0x12, m[off+10]^0xA4, m[off+11]^0x42].join('.');
          out = `${host}: public mapping = ${ip}:${port}`;
        }
        off += 4 + len + ((4 - (len % 4)) % 4);
      }
      sock.close(); res(out);
    });
    sock.on('error', (e) => { clearTimeout(t); sock.close(); res(`${host}: HATA ${e.code}`); });
    sock.send(msg, port, host);
  });
}
(async () => {
  console.log(await probe('stun.l.google.com', 19302));
})();
