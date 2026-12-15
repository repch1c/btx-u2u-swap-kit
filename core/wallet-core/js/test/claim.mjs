// The maker's BTC claim through the JS package (11.12.2026):
// 1. every case of tests/lightwallet/btc_claim_vectors.json gives SwapNet's sighash, txid and raw claim;
// 2. refused inputs give the core's reject codes;
// 3. JS and native Rust answer byte for byte the same, also for seeded mutations of the requests.
//   node js/test/claim.mjs [mutations] [seed]      (DUMP=path writes the cases for test/hermes.mjs)
import { readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { callRaw } from '../target/pkg/index.mjs';

const root = new URL('../../../', import.meta.url);
const v = JSON.parse(readFileSync(new URL('tests/lightwallet/btc_claim_vectors.json', root)));
const call = (r) => JSON.parse(callRaw(JSON.stringify(r)));
const fails = [];
let n = 0;
const canon = (x) => (x && typeof x === 'object' && !Array.isArray(x)
  ? Object.fromEntries(Object.keys(x).sort().map((k) => [k, canon(x[k])])) : x);
const eq = (got, want, what) => {
  n += 1;
  if (JSON.stringify(canon(got)) !== JSON.stringify(canon(want))) fails.push(`${what}: got ${JSON.stringify(got)} want ${JSON.stringify(want)}`);
};

const req = (c, extra = {}) => ({
  txid: c.txid, vout: c.vout, value: c.amount, fee: c.fee, destination: c.destination, script: c.script, ...extra,
});
const der = (c) => c.signature.slice(0, -2);
const guard = (c) => ({ funding_depth: 3, min_depth: 3, tip_height: Math.max(0, c.refund_height - 20), margin_blocks: 10 });
const requests = [];
for (const c of v.claims) {
  eq(call({ cmd: 'btc_htlc_parse', script: c.script }),
    { hash: c.hash, claim_pub: c.claim_pub, refund_pub: c.refund_pub, refund_height: c.refund_height }, `${c.name} parse`);
  const want = { sighash: c.sighash, txid: c.claim_txid, claim_pub: c.claim_pub, hash: c.hash };
  eq(call({ cmd: 'btc_claim_sighash', ...req(c), secret: c.secret }), want, `${c.name} sighash with secret`);
  if (c.refund_height > 11) eq(call({ cmd: 'btc_claim_sighash', ...req(c), presign: guard(c) }), want, `${c.name} presign sighash`);
  else eq(call({ cmd: 'btc_claim_sighash', ...req(c), presign: guard(c) }), { error: 'PRESIGN_REFUND_NEAR' }, `${c.name} presign near refund`);
  eq(call({ cmd: 'btc_claim_finish', ...req(c, { signature: der(c), secret: c.secret }) }),
    { tx: c.tx, txid: c.claim_txid }, `${c.name} finish`);
  requests.push({ cmd: 'btc_claim_sighash', ...req(c), presign: guard(c) }, { cmd: 'btc_claim_sighash', ...req(c), secret: c.secret }, { cmd: 'btc_claim_finish', ...req(c, { signature: der(c), secret: c.secret }) });
}
for (const c of v.refunds) {
  const r = { txid: c.txid, vout: c.vout, value: c.amount, fee: c.fee, destination: c.destination, script: c.script };
  eq(call({ cmd: 'btc_refund_sighash', ...r }),
    { sighash: c.sighash, txid: c.refund_txid, refund_pub: c.refund_pub, refund_height: c.refund_height }, `${c.name} sighash`);
  eq(call({ cmd: 'btc_refund_finish', ...r, signature: c.signature.slice(0, -2) }), { tx: c.tx, txid: c.refund_txid }, `${c.name} finish`);
  requests.push({ cmd: 'btc_refund_sighash', ...r }, { cmd: 'btc_refund_finish', ...r, signature: c.signature.slice(0, -2) });
}
{
  const [c, o] = v.refunds;
  const r = { txid: c.txid, vout: c.vout, value: c.amount, fee: c.fee, destination: c.destination, script: c.script };
  eq(call({ cmd: 'btc_refund_finish', ...r, signature: o.signature.slice(0, -2) }), { error: 'BTC_SIGNATURE' }, 'refund: another signature');
}
const [a, b] = v.claims;
eq(call({ cmd: 'btc_claim_finish', ...req(a, { signature: der(a), secret: b.secret }) }), { error: 'PREIMAGE' }, 'wrong secret');
eq(call({ cmd: 'btc_claim_finish', ...req(a, { signature: der(b), secret: a.secret }) }), { error: 'BTC_SIGNATURE' }, 'wrong signature');
eq(call({ cmd: 'btc_claim_finish', ...req(a, { fee: String(Number(a.fee) + 1), signature: der(a), secret: a.secret }) }),
  { error: 'BTC_SIGNATURE' }, 'other fee level, same signature');
eq(call({ cmd: 'btc_claim_sighash', ...req(a, { fee: 1 }), secret: a.secret }), { error: 'JS_AMOUNT' }, 'fee as a JSON number');
eq(call({ cmd: 'btc_claim_sighash', ...req(a) }), { error: 'PRESIGN_GUARD_REQUIRED' }, 'neither secret nor presign');
eq(call({ cmd: 'btc_claim_sighash', ...req(a), secret: a.secret, presign: guard(a) }), { error: 'PRESIGN_GUARD_REQUIRED' }, 'both');
eq(call({ cmd: 'btc_claim_sighash', ...req(a), secret: b.secret }), { error: 'PREIMAGE' }, 'wrong secret for an immediate claim');
const c12 = v.claims.find((c) => c.refund_height === 65535);
eq(call({ cmd: 'btc_claim_sighash', ...req(c12), presign: { ...guard(c12), funding_depth: 2 } }), { error: 'PRESIGN_FUNDING_DEPTH' }, 'presign: funding too shallow');
eq(call({ cmd: 'btc_claim_sighash', ...req(c12), presign: { ...guard(c12), tip_height: 65525 } }), { error: 'PRESIGN_REFUND_NEAR' }, 'presign: refund near');
eq(call({ cmd: 'btc_claim_sighash', ...req(c12), presign: { ...guard(c12), min_depth: 0 } }), { error: 'PRESIGN_GUARD' }, 'presign: min_depth 0');
eq(call({ cmd: 'btc_claim_sighash', ...req(c12), presign: { ...guard(c12), extra: 1 } }), { error: 'PRESIGN_GUARD' }, 'presign: unknown field');
for (const r of v.scripts_refused) {
  const got = call({ cmd: 'btc_htlc_parse', script: r.script });
  eq(typeof got.error, 'string', `refused ${r.name}`);
  requests.push({ cmd: 'btc_htlc_parse', script: r.script }, { cmd: 'btc_claim_sighash', ...req(a, { script: r.script }), presign: guard(a) });
}

// JS vs native on the vectors and seeded mutations (flip a hex digit, drop or change a field).
let seed = Number(process.argv[3] ?? 1125);
const rnd = (k) => { seed = (seed * 1103515245 + 12345) % 2147483648; return seed % k; };
const total = Number(process.argv[2] ?? 3000);
const base = [...requests];
for (let i = 0; i < total; i++) {
  const r = { ...base[rnd(base.length)] };
  const keys = Object.keys(r).filter((k) => k !== 'cmd');
  const k = keys[rnd(keys.length)];
  const t = rnd(4);
  if (t === 0) delete r[k];
  else if (t === 1 && typeof r[k] === 'string' && r[k].length) {
    const p = rnd(r[k].length);
    r[k] = r[k].slice(0, p) + '0123456789abcdef'[rnd(16)] + r[k].slice(p + 1);
  } else if (t === 2) r[k] = [0, '', null, 'zz', 4294967296, '18446744073709551616'][rnd(6)];
  else r[k] = typeof r[k] === 'string' ? r[k].slice(0, rnd(r[k].length + 1)) : r[k];
  requests.push(r);
}
const lines = requests.map((r) => JSON.stringify(r));
const bin = new URL('../../target/release/call_native', import.meta.url).pathname;
const native = spawnSync(bin, { input: lines.join('\n') + '\n', maxBuffer: 1 << 30, encoding: 'utf8' }).stdout.trim().split('\n');
let diff = 0, accepted = 0;
lines.forEach((l, i) => {
  const js = callRaw(l);
  if (js !== native[i]) { diff += 1; if (diff < 5) fails.push(`diff ${l} js ${js} native ${native[i]}`); }
  if (!js.includes('"error"')) accepted += 1;
});
eq(diff, 0, 'JS vs native differences');
// For test/hermes.mjs: every request with the native Rust answer (DUMP=path).
if (process.env.DUMP) writeFileSync(process.env.DUMP, JSON.stringify(lines.map((l, i) => [l, native[i]])));
console.log(`claim requests ${lines.length}, accepted ${accepted}, JS vs native differences ${diff}`);
if (fails.length) { console.error(fails.slice(0, 20).join('\n')); console.error(`FAIL ${fails.length} of ${n}`); process.exit(1); }
console.log(`ok ${n} checks`);
