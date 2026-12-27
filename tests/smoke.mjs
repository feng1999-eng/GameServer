// Node 26, no dependencies. Run from GameServer with node tests/smoke.mjs.
// For remote use, set GS_URL to wss://…/ws and inject GS_ACCESS through the environment.
// Add --saves to test the same endpoint's save API. Writes one reusable
// synthetic peerlab slot, never a room member's personal save.
import { createHmac, randomBytes } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';

const endpoint = process.env.GS_URL || 'ws://127.0.0.1:17890/ws';
const secret = process.env.GS_ACCESS ?? '';
const sockets = new Set();
let phase = 'configuration';

// Only fixed diagnostic labels may be printed. No packet, error object, URL or credential.
class CheckFailure extends Error {}
function check(condition, label) {
  if (!condition) throw new CheckFailure(label);
}

function validateEndpoint() {
  const url = new URL(endpoint);
  const loopback = ['127.0.0.1', '[::1]', 'localhost'].includes(url.hostname);
  check(url.protocol === 'wss:' || (url.protocol === 'ws:' && loopback), 'require WSS outside loopback');
  check(!url.username && !url.password && !url.search && !url.hash, 'unexpected URL credentials or parameters');
  check(Buffer.byteLength(secret) <= 96, 'GS_ACCESS too long');
  check(process.env.NODE_TLS_REJECT_UNAUTHORIZED !== '0', 'TLS certificate verification disabled');
}

// Minimal protobuf v1 support for Hello and Welcome (uint32 + UTF-8).
function hello({ game, version = 1, code, resume }) {
  const bytes = [0];
  function uint(n) {
    while (n >= 128) { bytes.push((n & 127) | 128); n >>>= 7; }
    bytes.push(n);
  }
  function string(field, value) {
    if (!value) return;
    const data = Buffer.from(value);
    uint(field * 8 + 2);
    uint(data.length);
    bytes.push(...data);
  }
  string(1, game);
  uint(16);
  uint(version);
  string(3, code);
  string(4, resume);
  string(5, secret);
  return Buffer.from(bytes);
}

function welcome(frame) {
  check(frame[0] === 0, 'expected Welcome');
  let p = 1;
  function uint() {
    let n = 0;
    for (let shift = 0; shift <= 28; shift += 7) {
      const b = frame[p++];
      check(b !== undefined && (shift < 28 || b < 16), 'invalid uint32');
      n += (b & 127) * 2 ** shift;
      if (b < 128) return n;
    }
  }
  const fields = [];
  while (p < frame.length) {
    const tag = uint(), n = uint();
    check([10, 16, 24, 34, 40, 48].includes(tag) && fields[tag >>> 3] === undefined, 'unexpected Welcome field');
    if ((tag & 7) === 0) fields[tag >>> 3] = n;
    else {
      check((tag & 7) === 2 && n <= frame.length - p, 'invalid protobuf field');
      fields[tag >>> 3] = frame.toString('utf8', p, p + n);
      p += n;
    }
  }
  const [, code, seat = 0, epoch, resume, mask, reserved = -1] = fields;
  check(/^\d{6}$/.test(code) && epoch > 0 && /^[a-f0-9]{32}$/.test(resume), 'invalid room identity');
  return { code, seat, epoch, resume, mask, reserved };
}

async function dial(request) {
  const ws = new WebSocket(endpoint);
  sockets.add(ws);
  ws.binaryType = 'arraybuffer';
  const reader = new ReadableStream({
    start(ctrl) {
      ws.onopen = () => ctrl.enqueue('open');
      ws.onmessage = e => { if (e.data.byteLength !== 1 || new Uint8Array(e.data)[0] !== 125) ctrl.enqueue(e.data); };
      ws.onerror = () => ctrl.enqueue('error');
      ws.onclose = event => {
        if (!event.wasClean) ctrl.enqueue('unclean');
        sockets.delete(ws);
        ctrl.close();
      };
    },
  }).getReader();
  async function next() {
    const timeout = new AbortController();
    try {
      const event = await Promise.race([
        reader.read(),
        delay(8000, null, { signal: timeout.signal }),
      ]);
      check(event, 'WebSocket timed out');
      check(event.value !== 'error', 'WebSocket transport failed');
      check(event.value !== 'unclean', 'incomplete WebSocket close handshake');
      return event.value;
    } finally {
      timeout.abort();
    }
  }
  check(await next() === 'open', 'connection did not open');
  ws.send(hello(request));
  return {
    ws,
    async read() {
      const frame = await next();
      check(frame instanceof ArrayBuffer, 'expected binary frame');
      return Buffer.from(frame);
    },
    async disconnect() { ws.close(); await this.closed(); },
    async closed() { check(await next() === undefined, 'expected socket close'); },
  };
}

async function expectError(peer, error) {
  const frame = await peer.read();
  check(frame[0] === 127 && frame.toString('utf8', 1) === error, 'expected ' + error);
  await peer.closed();
}

async function join(request, seat, mask) {
  const peer = await dial(request);
  const first = await peer.read();
  check(first[0] !== 127 || first.toString('utf8', 1) !== 'ACCESS', 'check GS_ACCESS');
  const id = welcome(first);
  check(id.seat === seat && id.mask === mask, 'unexpected seat or mask');
  if (request.code) check(id.code === request.code, 'joined wrong room');
  if (request.resume) {
    check(id.resume === request.resume && id.epoch === request.epoch, 'resume changed identity');
  }
  return { ...peer, id: { game: request.game, ...id } };
}

async function update(peer, mask, reserved = mask) {
  const id = welcome(await peer.read());
  if (process.argv.includes('--reservations')) check(id.reserved === reserved, 'wrong reserved seats');
  check(id.mask === mask && ['code', 'seat', 'epoch', 'resume'].every(k => peer.id[k] === id[k]),
    'incorrect membership update');
}

async function addGuest(host) {
  const { game, code, epoch, resume } = host.id;
  const guest = await join({ game, code }, 1, 3);
  check(guest.id.epoch === epoch && guest.id.resume !== resume, 'incorrect guest identity');
  await update(host, 3);
  return guest;
}

async function relay(sender, receiver, kind, seq) {
  const bytes = Buffer.alloc(14);
  bytes[0] = kind;
  bytes[1] = sender.id.seat;
  bytes[2] = kind === 2 ? 255 : receiver.id.seat;
  bytes.writeUInt32LE(sender.id.epoch, 4);
  bytes.writeUInt32LE(seq, 8);
  bytes[12] = 0xaa;
  bytes[13] = seq;
  sender.ws.send(bytes);
  check((await receiver.read()).equals(bytes), 'wrong relay payload or room');
}

async function leave(peer) {
  peer.ws.send(Uint8Array.of(126));
  await peer.closed();
}

async function smoke() {
  validateEndpoint();
  phase = 'open two rooms';
  let host = await join({ game: 'ninjareel' }, 0, 1);
  const other = await join({ game: 'peerlab' }, 0, 1);
  check(host.id.code !== other.id.code, 'duplicate room');
  const { game, code } = host.id;
  phase = 'invalid join and cross-game isolation';
  await expectError(await dial({ game, code: '12' }), 'BAD_CODE');
  await expectError(await dial({ game, code, version: 2 }), 'VERSION');
  await expectError(await dial({ game: other.id.game, code }), 'NO_ROOM');
  await expectError(await dial({ game, code, resume: other.id.resume }), 'BAD_RESUME');
  console.log('PASS invalid joins, protocol version and cross-game isolation');

  phase = 'paired relay';
  let guest = await addGuest(host);
  const second = await addGuest(other);
  await expectError(await dial({ game, code }), 'FULL');
  // FIFO assertions make any cross-room or echo packet fail the next read.
  await relay(guest, host, 1, 1);
  await relay(host, guest, 2, 2);
  await relay(second, other, 1, 3);
  await relay(other, second, 3, 4);
  await relay(host, guest, 3, 5);
  console.log('PASS independent rooms, input, broadcast and private event');

  phase = 'guest disconnect and resume';
  await guest.disconnect();
  await update(host, 1, 3);
  await expectError(await dial({ game, code }), 'FULL');
  guest = await join(guest.id, 1, 3);
  await update(host, 3);
  await relay(guest, host, 1, 6);

  phase = 'live connection replacement';
  const previous = guest;
  guest = await join(previous.id, 1, 3);
  await previous.closed();
  await update(host, 3);
  await relay(host, guest, 2, 7);
  console.log('PASS guest reconnect and live connection replacement');

  phase = 'host away and resume';
  await host.disconnect();
  await update(guest, 2, 3);
  await expectError(await dial({ game, code }), 'HOST_AWAY');
  host = await join(host.id, 0, 3);
  await update(guest, 3);
  await relay(guest, host, 1, 8);
  await relay(host, guest, 2, 9);
  console.log('PASS host offline, paused admissions, resume and bidirectional relay');

  phase = 'explicit guest and host departure';
  await leave(guest);
  await update(host, 1);
  await expectError(await dial(guest.id), 'BAD_RESUME');
  const retired = guest.id.resume;
  guest = await addGuest(host);
  check(guest.id.resume !== retired, 'new guest inherited retired credentials');
  await leave(host);
  await expectError(guest, 'ROOM_CLOSED');
  await expectError(await dial({ game, code }), 'NO_ROOM');
  await relay(other, second, 2, 10);
  await leave(other);
  await expectError(second, 'ROOM_CLOSED');
  console.log('PASS guest seat release, host disband and surviving room');
}

async function fourSeats() {
  phase = 'four-player fanout';
  const game = 'peerlab';
  const host = await join({ game }, 0, 1), peers = [host];
  const code = host.id.code;
  for (let i = 1; i <= 3; ++i) {
    const mask = (2 << i) - 1;
    const guest = await join({ game, code }, i, mask);
    await Promise.all(peers.map(p => update(p, mask)));
    peers.push(guest);
  }
  await expectError(await dial({ game, code }), 'FULL');
  await relay(host, peers[2], 3, 1);
  await relay(host, peers[1], 2, 2);
  for (const p of peers.slice(2)) {
    const packet = await p.read();
    check(packet[0] === 2 && packet[2] === 255 && packet[13] === 2, 'private event leaked or broadcast missing');
  }
  for (const p of peers.slice(1)) await relay(p, host, 1, 3);
  await leave(host);
  await Promise.all(peers.slice(1).map(p => expectError(p, 'ROOM_CLOSED')));
  console.log('PASS four seats, targeted send, fanout to three peers and teardown');
}

// One game-sized, synthetic 30 Hz session. Both clients run on the same computer.
// Records the relay hop + client scheduling latency, not game input-to-display latency.
async function sustained() {
  validateEndpoint();
  phase = 'sustained 30 Hz relay';
  const host = await join({game:'ninjareel'}, 0, 1), guest = await addGuest(host);
  const steps = 900, samples = [];
  const packet = (kind, n) => {
    const msg = Buffer.alloc(kind === 1 ? 27 : 42);
    msg.set([kind, kind === 1 ? 1 : 0, kind === 1 ? 0 : 1, 0]);
    msg.writeUInt32LE(host.id.epoch, 4);
    msg.writeUInt32LE(n, 8);
    return msg;
  };
  const sentAt = new Float64Array(steps);
  async function receive(peer, kind) {
    for(let n = 0; n < steps; ++n) {
      const frame = await peer.read();
      samples.push(performance.now()-sentAt[n]);
      check(frame.equals(packet(kind,n)), 'out-of-order payload');
    }
  }
  const start = performance.now();
  async function send() {
    for(let n = 0; n < steps; ++n) {
      await delay(Math.max(0, start + 1000 * n / 30 - performance.now()));
      sentAt[n] = performance.now();
      guest.ws.send(packet(1,n));
      host.ws.send(packet(2,n));
    }
  }
  await Promise.all([receive(host,1), receive(guest,2), send()]);
  const elapsed = performance.now()-start;
  samples.sort((a,b)=>a-b);
  await leave(host);
  await expectError(guest, 'ROOM_CLOSED');
  console.log('PASS 1800 frames at 30 Hz, 62100 payload bytes including relay headers, duration ms',
      Math.round(elapsed), 'relay hop p50/p95 ms', Math.round(samples[900]), Math.round(samples[1710]));
}

async function expiry() {
  validateEndpoint();
  phase = 'real-time reservation expiry';
  const host = await join({game:'ninjareel'}, 0, 1), guest = await addGuest(host);
  const start = performance.now();
  await guest.disconnect();
  await update(host, 1, 3);
  await expectError(await dial({game:'ninjareel', code:host.id.code}), 'FULL');
  // Ping/pong continues during the wait. The expiry notification waits in the reader.
  await delay(57000);
  await update(host, 1, 1);
  const seconds=(performance.now()-start)/1000;
  check(seconds > 59 && seconds < 65, 'unexpected retention time');
  await expectError(await dial(guest.id), 'BAD_RESUME');
  const next=await addGuest(host);
  await leave(host);
  await expectError(next, 'ROOM_CLOSED');
  console.log('PASS guest reservation expired and replaced after', seconds.toFixed(1), 'seconds');
}

async function saves() {
  phase = 'save API';
  const base = new URL(endpoint);
  base.protocol = base.protocol === 'wss:' ? 'https:' : 'http:';
  // Reuse the synthetic owner across runs, even after a relay restart.
  const owner = createHmac('sha256', secret).update('smoke/v1/peerlab').digest('hex');
  const marker = Buffer.from('GS-smoke-v1\0');
  const payload = Buffer.concat([marker, randomBytes(16)]);
  const request = randomBytes(16).toString('hex');
  async function call({ slot = 'peerlab/7', key = owner, put, body, id = request } = {}) {
    const headers = {};
    if (secret) headers.authorization = 'Bearer ' + secret;
    if (key) headers['x-save-key'] = key;
    if (put !== undefined) {
      headers['x-request-id'] = id;
      headers['x-format-version'] = '2';
      headers['x-expected-revision'] = String(put);
      headers['content-type'] = 'application/octet-stream';
    }
    const res = await fetch(new URL('/v1/saves/' + slot, base), {
      method: put === undefined ? 'GET' : 'PUT',
      redirect: 'error', signal: AbortSignal.timeout(8000), headers, body,
    });
    return {
      status: res.status,
      rev: res.headers.get('x-revision'),
      format: res.headers.get('x-format-version'),
      bytes: Buffer.from(await res.arrayBuffer()),
    };
  }
  check((await call({ key: null })).status === 401, 'missing save key accepted');
  const initial = await call();
  const revision = initial.status === 404 ? 0 : Number(initial.rev);
  if (initial.status !== 404) {
    check(initial.status === 200 && initial.format === '2' && Number.isSafeInteger(revision) && revision > 0 &&
      initial.bytes.length === payload.length && initial.bytes.subarray(0, marker.length).equals(marker),
      'refusing to change an unrecognized save');
  }
  const expected = String(revision + 1);
  for (const stage of ['save write', 'idempotent retry']) {
    phase = stage;
    const result = await call({ put: revision, body: payload });
    check(result.status === 200 && result.rev === expected && result.format === '2' && !result.bytes.length,
      'bad write receipt');
  }
  phase = 'save conflict';
  const conflict = await call({ put: revision, body: marker, id: randomBytes(16).toString('hex') });
  check(conflict.status === 409 && conflict.rev === expected, 'stale revision accepted');
  const mismatch = await call({ put: revision, body: marker });
  check(mismatch.status === 409 && mismatch.rev === expected, 'request ID reused with changed data');
  phase = 'save read and isolation';
  const read = await call();
  check(read.status === 200 && read.rev === expected && read.format === '2' && read.bytes.equals(payload),
    'incorrect save data');
  for (const options of [{ key: randomBytes(32).toString('hex') }, { slot: 'ninjareel/7' }, { slot: 'peerlab/6' }]) {
    check((await call(options)).status === 404, 'private slot visible outside its scope');
  }
  console.log('PASS save read/write, idempotency, revision conflicts and owner/game/slot isolation');
}

try {
  if (process.argv.includes('--expiry')) await expiry();
  else if (process.argv.includes('--sustained')) await sustained();
  else { await smoke(); await fourSeats(); }
  if (process.argv.includes('--saves')) await saves();
} catch (error) {
  console.error('FAIL', phase, error instanceof CheckFailure ? error.message : 'unexpected failure');
  process.exitCode = 1;
} finally {
  for (const ws of sockets) {
    if (ws.readyState === WebSocket.OPEN) ws.send(Uint8Array.of(126));
    ws.close();
  }
}
