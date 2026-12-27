// Node 26. Only launches local fixtures. Run cargo build --locked first.
import assert from 'node:assert/strict';
import {spawn, execFileSync} from 'node:child_process';
import {once} from 'node:events';
import {createServer} from 'node:net';
import {randomBytes} from 'node:crypto';
import {setTimeout as wait} from 'node:timers/promises';
import {join} from 'node:path';

const host = '127.0.0.1';
async function port() {
  const server = createServer().listen(0,host);
  await once(server,'listening');
  const value = server.address().port;
  await new Promise(resolve => server.close(resolve));
  return value;
}
const business = await port();
let admin = await port();
while (admin === business) admin = await port();
const binary = join(JSON.parse(execFileSync('cargo',['metadata','--locked','--offline','--no-deps','--format-version=1'])).target_directory,'debug/game-relay');
const env = {...process.env,GS_PORT:String(business),GS_DB:':memory:',GS_PRIVATE:'1',
  GS_ACCESS:randomBytes(32).toString('hex'), GS_CONFIG:'config/games.toml',
  GS_URL:'ws://'+host+':'+business+'/ws',GS_METRICS_PORT:String(admin)};
const service = spawn(binary,[],{env,stdio:'inherit'});
const closed = once(service,'exit');
const url = p => 'http://'+host+':'+p;
async function until(check) {
  for (let i=0;i<80;i++) {
    assert.equal(service.exitCode,null);
    if (await check()) return;
    await wait(150);
  }
  throw Error('local fixture timed out');
}
async function run(cmd,args) {
  const child = spawn(cmd,args,{env,stdio:'inherit'});
  const [code] = await once(child,'exit');
  assert.equal(code,0);
}
try {
  await until(async () => (await fetch(url(business)+'/healthz').catch(()=>null))?.ok);
  assert.equal((await fetch(url(business)+'/metrics')).status,404);
  assert.equal((await fetch(url(admin)+'/healthz')).status,404);
  await run(process.execPath,['tests/smoke.mjs','--reservations','--saves']);
  await until(async () => {
    const response = await fetch(url(admin)+'/metrics');
    if (!response.ok) return false;
    const body = await response.text();
    assert.ok(!body.includes(env.GS_ACCESS));
    assert.ok(body.trim().split('\n').every(line=>/^gs_[a-z_]+(\{game="(peerlab|mahjong|ninjareel)"\})? [0-9.]+$/.test(line)));
    if (['darwin','linux'].includes(process.platform)) assert.match(body,/gs_peak_rss_bytes [1-9]/);
    return /gs_relay_bytes_total\{game="peerlab"\} [1-9]/.test(body) && /gs_save_requests_total [1-9]/.test(body);
  });
  console.log('PASS private metrics isolation, labels, relay and save counters');
  if (process.argv.includes('--full')) {
    await run(process.execPath,['tests/smoke.mjs','--sustained']);
    await run('bash',['tests/mono.sh']);
    await run(process.execPath,['tests/smoke.mjs','--reservations','--expiry']);
  }
} finally {
  service.kill();
  await closed;
}
