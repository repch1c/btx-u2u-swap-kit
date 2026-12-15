// Differential test: the JS package (wasm2js) and the native Rust build of the same binding must
// answer every request byte for byte the same. Requests are vector cases, mutated, plus random
// terms and keys. Seeded, so a failure is reproducible.
// Run (from wallet-core): cargo build --offline && cargo build --offline --release -p btx-swap-core-js
//   then js/build.sh && node js/test/diff.mjs [count] [seed]
// Wallet signatures for the refund come from the test tool refcheck (k256, as a wallet would).
import { readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { callRaw } from '../target/pkg/index.mjs';

const COUNT = Number(process.argv[2] ?? 20000);
let seed = Number(process.argv[3] ?? 1125) >>> 0;
const rnd = () => { // mulberry32
  seed = (seed + 0x6d2b79f5) >>> 0;
  let t = seed;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};
const pick = (a) => a[Math.floor(rnd() * a.length)];
const int = (n) => Math.floor(rnd() * n);
const hexOf = (n) => Array.from({ length: n }, () => int(256).toString(16).padStart(2, '0')).join('');

const root = new URL('../../../', import.meta.url);
const raw = (p) => readFileSync(new URL(p, root), 'utf8');
const load = (p) => JSON.parse(raw(p), (k, v, ctx) => (typeof v === 'number' ? JSON.rawJSON(ctx.source) : v));

const qv = load('tests/btxindex/vectors.json');
const resolve = (v) =>
  typeof v === 'string' && v.startsWith('@') ? qv.blobs[v.slice(1)]
  : Array.isArray(v) ? v.map(resolve)
  : v && typeof v === 'object' && !JSON.isRawJSON(v) ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, resolve(x)]))
  : v;
const quorumCases = qv.cases.map(resolve);
const pv = load('tests/lightwallet/p2mr_btxd_vectors.json');
const rv = load('tests/lightwallet/rescue_vectors.json');
const keys = rv.keys;
const amt = (x) => (JSON.isRawJSON(x) ? x.rawJSON : String(x));
const keyOf = (pub) => keys.find((k) => k.pub === pub)?.priv;
const bin = new URL('../../target/release/call_native', import.meta.url).pathname;
const refcheck = new URL('../../target/debug/refcheck', import.meta.url).pathname;
const runLines = (exe, ls) => {
  const r = spawnSync(exe, { input: ls.join('\n') + '\n', maxBuffer: 1 << 30, encoding: 'utf8' });
  if (r.status !== 0) { console.error(r.stderr); process.exit(1); }
  return r.stdout.split('\n');
};

// ---- mutations on JSON values ----
const BIG = ['18446744073709551615', '18446744073709551616', '9007199254740993', '-1', '0', '1.0', '1e3', '4294967296'];
function mutateValue(v) {
  const r = rnd();
  if (typeof v === 'string' && /^[0-9a-f]+$/.test(v) && v.length) {
    if (r < 0.4) { const i = int(v.length); return v.slice(0, i) + pick('0123456789abcdefA'.split('')) + v.slice(i + 1); }
    if (r < 0.6) return v.slice(0, -2);
    if (r < 0.7) return v + '00';
  }
  if (r < 0.15) return null;
  if (r < 0.3) return JSON.rawJSON(pick(BIG));
  if (r < 0.4) return pick([true, 'x', [], {}, '']);
  return v;
}
function mutate(obj, depth = 0) {
  if (Array.isArray(obj)) {
    const a = obj.map((x) => (rnd() < 0.2 ? mutate(x, depth + 1) : x));
    if (rnd() < 0.1 && a.length) a.splice(int(a.length), 1);
    if (rnd() < 0.05 && a.length) a.push(a[int(a.length)]);
    return a;
  }
  if (obj && typeof obj === 'object' && !JSON.isRawJSON(obj)) {
    const o = { ...obj };
    for (const k of Object.keys(o)) {
      const r = rnd();
      if (r < 0.05) delete o[k];
      else if (r < 0.2) o[k] = mutate(o[k], depth + 1);
    }
    return o;
  }
  return mutateValue(obj);
}

// ---- request generators ----
// 0.2.5: a key profile and a chain state, valid, at the edges, or broken.
function profileAndState() {
  const o = {};
  const p = pick(['ml-dsa-44', 'ml-dsa-44', 'slh-dsa-128s', undefined, 'mldsa', 44]);
  if (p !== undefined) o.key_profile = p;
  const r = rnd();
  if (r < 0.15) return o;
  if (r < 0.3) { o.chain_state = null; return o; }
  if (r < 0.37) { o.chain_state = pick(['x', 1, [], { tipHeight: 1, mldsaDisableHeight: null }, { tip_height: 1 }]); return o; }
  const cs = { tip_height: pick([int(3000), 0, 2147483647, 2147483648, -1]),
    mldsa_disable_height: pick([null, null, int(4000), 960, 961, 1, 0, 2147483646, 2147483647]) };
  if (rnd() < 0.5) cs.margin_blocks = pick([0, 144, 10000, 10001, int(300)]);
  o.chain_state = cs;
  return o;
}
const gens = [
  () => { const c = quorumCases[int(quorumCases.length)];
    const request = 'min_value' in c.request && rnd() < 0.9 ? { ...c.request, min_value: amt(c.request.min_value) } : c.request;
    const q = { cmd: 'decide', request, answers: c.answers, quorum: c.quorum };
    return rnd() < 0.8 ? mutate(q) : q; },
  () => { const c = pv.cases[int(pv.cases.length)];
    const q = { cmd: 'p2mr_htlc', chain: pick(['regtest', 'main', 'test', 'x']), hash: c.hash, claim_pub: c.claim_pubkey,
      refund_locktime: c.refund_locktime, refund_pub: c.refund_pubkey };
    return rnd() < 0.5 ? mutate(q) : q; },
  () => { const c = rv.btc_scripts[int(rv.btc_scripts.length)];
    const q = { cmd: 'btc_htlc', chain: pick(['regtest', 'main', 'test']), hash: rnd() < 0.5 ? c.hash : hexOf(32),
      claim_pub: c.claim_pub, refund_pub: c.refund_pub, refund_height: rnd() < 0.5 ? c.refund_height : int(600_000_000) };
    return rnd() < 0.4 ? mutate(q) : q; },
  () => ({ cmd: 'plan', params: pick(['proposed_mainnet', 'lab']), h_btc: int(1e6), t_btc: int(1e6), h_btx: int(1e6), t_btx: int(1e6) }),
  // heights only and a margin of at least 1 (0.2.3): around 500,000,000 and with custom params
  () => { const t = pick([499999999, 500000000, 1800000000, int(1e6)]); const m = pick([0, 1, 2, 60]);
    const params = pick(['lab', { btc_spacing_s: 600, btx_spacing_s: 90, maker_window_s: 3600, claim_margin: m, min_depth: int(5) }]);
    return pick([{ cmd: 'plan', params, h_btc: t - 1 - int(500), t_btc: pick([t, 499999999, 500000000]), h_btx: t - 1 - int(100), t_btx: t },
      { cmd: 'may_claim', params, verdict: { ok: true, code: 'LOCK_OK', tip_max: t - int(70) }, t_btx: t }]); },
  () => mutate(rv.plan[int(rv.plan.length)] && { cmd: 'plan', ...rv.plan[int(rv.plan.length)] }),
  () => { const c = rv.claim[int(rv.claim.length)]; const q = { cmd: 'may_claim', params: c.params, verdict: c.verdict, t_btx: c.t_btx };
    return rnd() < 0.5 ? mutate(q) : q; },
  // rescue: load the valid and refused files, as text, sometimes with one character changed
  () => { const c = pick([...rv.valid, ...rv.refused]); let t = JSON.stringify(c.file);
    if (rnd() < 0.5) { const i = int(t.length); t = t.slice(0, i) + pick('0123456789abcdef",:{}'.split('')) + t.slice(i + 1); }
    return { cmd: pick(['rescue_load', 'rescue_load', 'rescue_confirm']), file: t, read_back: rnd() < 0.7 ? t : JSON.stringify(pick(rv.valid).file) }; },
  // rescue: create from random keys and terms (secp point checks run in both)
  () => { const k1 = pick(keys), k2 = pick(keys); const f = pick(rv.valid).file;
    const big = () => pick([String(1 + int(1e9)), String(1 + int(1e12)), '9223372036854775807', '9223372036854775808', '18446744073709551615', '0', '01', 7]);
    return { cmd: 'rescue_create', terms: { chain: pick(['regtest', 'main', 'test']), maker_btc_claim_pub: k1.pub,
      maker_btx_refund_pub: f.btx.maker_refund_pub, btc_refund_height: 1 + int(800000), btx_refund_height: 1 + int(800000),
      sats: rnd() < 0.8 ? String(1 + int(1e9)) : big(), atoms: rnd() < 0.7 ? String(1 + int(1e12)) : big(), min_depth: 1 + int(20) },
      secret: hexOf(32), btc_refund_pub: rnd() < 0.9 ? k2.pub : pick(['02' + 'ff'.repeat(32), '04' + k2.pub.slice(2), k1.pub, '02' + '00'.repeat(31) + '05']),
      btc_refund_key_ref: pick(["wallet:m/84'/0'/0'/0/1", 'k', '', 'k'.repeat(201)]),
      btx_claim_pub: f.btx.claim_pub, claim_key_ref: pick(['qid:x', 'qid:ünïcödé-✓', '', 'q'.repeat(201)]) }; },
  // the BTC refund, step 1: random fee and destination on the funded files
  () => { const f = pick(rv.valid.filter((v) => v.file.btc.funding)).file;
    return { cmd: 'rescue_btc_refund_sighash', file: JSON.stringify(f), destination: pick(['0014' + hexOf(20), '0020' + hexOf(32), hexOf(int(40)), '']),
      fee: pick([String(1 + int(100000)), '0', amt(f.btc.funding.value), String(int(2e7)), 500]) }; },
  () => { const f = pick(rv.valid).file;
    return mutate({ cmd: pick(['rescue_with_funding', 'rescue_with_lock']), file: JSON.stringify(f), txid: hexOf(32), vout: int(10), value: String(1 + int(1e8)) }); },
  () => { const f = rv.valid.find((v) => v.file.btx.lock)?.file ?? pick(rv.valid).file; const c = quorumCases[int(quorumCases.length)];
    // t_btx (0.2.3): the file's, left out, or another number (RESCUE_T_BTX)
    const t = pick([Number(f.btx.refund_height?.rawJSON ?? f.btx.refund_height), undefined, int(1e6), 1800000000]);
    return { cmd: 'rescue_claim_check', file: JSON.stringify(f), answers: c.answers, quorum: c.quorum, params: pick(['lab', 'proposed_mainnet']), ...(t === undefined ? {} : { t_btx: t }) }; },
  // 0.2.5: BTX's ML-DSA-44 lock (key_profile) and the switch-off guard (chain_state), around the edges
  () => { const c = pv.cases[int(pv.cases.length)];
    const q = { cmd: 'p2mr_htlc', chain: pick(['regtest', 'main', 'test']), hash: c.hash, claim_pub: c.claim_pubkey,
      refund_locktime: pick([c.refund_locktime, int(3000), 499999999, 500000000]), refund_pub: c.refund_pubkey,
      ...profileAndState() };
    return rnd() < 0.3 ? mutate(q) : q; },
  () => { const q = { cmd: 'mldsa_guard', act: pick(['new_lock', 'reveal', 'reveal', 'x']), refund_height: pick([int(3000), undefined, -1, 'x']), ...profileAndState() };
    delete q.key_profile; return rnd() < 0.2 ? mutate(q) : q; },
  () => { const f = pick(rv.valid).file; const k1 = pick(keys), k2 = pick(keys);
    return { cmd: 'rescue_create', terms: { chain: f.chain, maker_btc_claim_pub: k1.pub, maker_btx_refund_pub: f.btx.maker_refund_pub,
      btc_refund_height: 1 + int(3000), btx_refund_height: 1 + int(3000), sats: String(1 + int(1e9)), atoms: String(1 + int(1e12)), min_depth: 1 + int(5) },
      secret: hexOf(32), btc_refund_pub: k2.pub, btc_refund_key_ref: 'k', btx_claim_pub: f.btx.claim_pub, claim_key_ref: 'qid:x', ...profileAndState() }; },
  () => { const f = pick(rv.valid.filter((v) => v.file.btx.lock)).file; const c = quorumCases[int(quorumCases.length)];
    const { key_profile, ...st } = profileAndState();
    return { cmd: 'rescue_claim_check', file: JSON.stringify(f), answers: c.answers, quorum: c.quorum, params: pick(['lab', 'proposed_mainnet']), ...st }; },
  () => pick(['', '{', 'null', '[]', '{"cmd":1}', '{"cmd":"nope"}', '{"cmd":"version"}', '"\\ud800"']),
];

const lines = [];
for (let i = 0; i < COUNT; i++) {
  const q = gens[i % gens.length]();
  lines.push(typeof q === 'string' ? q : JSON.stringify(q));
}

// The BTC refund, step 2, with real wallet signatures: sighash (native), sign (refcheck, k256),
// then finish requests, some with a wrong key, a changed byte or the fee changed after signing.
{
  const funded = rv.valid.filter((v) => v.file.btc.funding).map((v) => v.file);
  const base = Array.from({ length: Math.max(1, Math.floor(COUNT / 12)) }, () => {
    const f = pick(funded);
    return { file: JSON.stringify(f), destination: pick(['0014' + hexOf(20), '0020' + hexOf(32), '51' + hexOf(int(30))]),
      fee: String(200 + int(50000)), pub: f.btc.refund_pub };
  });
  const digests = runLines(bin, base.map((b) => JSON.stringify({ cmd: 'rescue_btc_refund_sighash', file: b.file, destination: b.destination, fee: b.fee })));
  const signs = runLines(refcheck, base.map((b, i) => JSON.stringify({ op: 'sign',
    priv: rnd() < 0.85 ? keyOf(b.pub) : pick(keys).priv, digest: JSON.parse(digests[i]).sighash ?? '00'.repeat(32) })));
  base.forEach((b, i) => {
    let der = JSON.parse(signs[i]).der ?? '';
    const r = rnd();
    if (r < 0.1 && der) { const j = 2 * int(der.length / 2); der = der.slice(0, j) + (der[j] === '0' ? '1' : '0') + der.slice(j + 1); }
    else if (r < 0.15) der += '01';
    const fee = r > 0.95 ? String(Number(b.fee) + 1) : b.fee;
    lines.push(JSON.stringify({ cmd: 'rescue_btc_refund_finish', file: b.file, destination: b.destination, fee, signature: der }));
  });
}

const t0 = Date.now();
const want = runLines(bin, lines);
const t1 = Date.now();
let diff = 0, errors = 0;
const byCmd = {};
for (let i = 0; i < lines.length; i++) {
  const got = callRaw(lines[i]);
  if (got.startsWith('{"error"')) errors++;
  let cmd = '?'; try { cmd = JSON.parse(lines[i]).cmd ?? '?'; } catch {}
  byCmd[cmd] = (byCmd[cmd] ?? 0) + 1;
  if (got !== want[i]) {
    if (diff++ < 5) console.error(`DIFF #${i}\n in:  ${lines[i].slice(0, 300)}\n js:  ${got.slice(0, 300)}\n rs:  ${want[i].slice(0, 300)}`);
  }
}
const t2 = Date.now();
console.log(`cases ${lines.length}, refused ${errors}, accepted ${lines.length - errors}; native ${t1 - t0} ms, js ${t2 - t1} ms`);
console.log(JSON.stringify(byCmd));
if (diff) { console.error(`FAIL ${diff} differences`); process.exit(1); }
// Requests with the NATIVE answers, for test/hermes.mjs (DUMP=path).
if (process.env.DUMP) writeFileSync(process.env.DUMP, JSON.stringify(lines.map((l, i) => [l, want[i]])));
console.log('0 differences');
