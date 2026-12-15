// The JS package against the same vector files the Rust crate and the Python reference pass.
// Run: node test/vectors.mjs   (after ./build.sh)
import { readFileSync, writeFileSync } from 'node:fs';
import { callRaw } from '../target/pkg/index.mjs';

// Every request and answer, so test/hermes.mjs can replay them on Hermes (DUMP=path).
const log = [];
const call = (request) => {
  const text = JSON.stringify(request);
  const answer = callRaw(text);
  log.push([text, answer]);
  return JSON.parse(answer);
};

const root = new URL('../../../', import.meta.url);
// Numbers keep their source text (JSON.rawJSON), so a float like 763200.0 reaches the core as
// written, as it would when the wallet hands over the file text it read from storage.
const load = (p) => JSON.parse(readFileSync(new URL(p, root), 'utf8'),
  (k, v, ctx) => (typeof v === 'number' ? JSON.rawJSON(ctx.source) : v));
const canon = (v) => JSON.stringify(v, (k, x) =>
  x && typeof x === 'object' && !Array.isArray(x) && !JSON.isRawJSON(x)
    ? Object.fromEntries(Object.keys(x).sort().map((key) => [key, x[key]])) : x);
// Amounts go to the core as decimal strings (protocol 2); the vector files hold them as numbers.
const amt = (x) => (JSON.isRawJSON(x) ? x.rawJSON : String(x));
let n = 0;
const fails = [];
const eq = (got, want, name) => {
  n++;
  if (canon(got) !== canon(want)) fails.push(`${name}: got ${JSON.stringify(got)} want ${JSON.stringify(want)}`);
};

// 1. Index quorum (29 cases)
{
  const vec = load('tests/btxindex/vectors.json');
  const resolve = (v) =>
    typeof v === 'string' && v.startsWith('@') ? vec.blobs[v.slice(1)]
    : Array.isArray(v) ? v.map(resolve)
    : v && typeof v === 'object' && !JSON.isRawJSON(v) ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, resolve(x)]))
    : v;
  eq(vec.cases.length, 29, 'quorum count');
  for (const c0 of vec.cases) {
    const c = resolve(c0);
    const request = 'min_value' in c.request ? { ...c.request, min_value: amt(c.request.min_value) } : c.request;
    const got = call({ cmd: 'decide', request, answers: c.answers, quorum: c.quorum });
    if (c.expect.error) { eq(got.error, c.expect.error, c.name); continue; }
    eq([got.ok, got.code], [c.expect.ok, c.expect.code], c.name);
    if ('depth' in c.expect) eq(got.depth, c.expect.depth, c.name + ' depth');
  }
}

// 2. P2MR HTLC against btxd v0.34.16 (42 cases; since 0.2.4 a lock with an ML-DSA key is refused)
{
  const vec = load('tests/lightwallet/p2mr_btxd_vectors.json');
  let made = 0, refused = 0, mldsa = 0;
  for (const c of vec.cases) {
    const got = call({ cmd: 'p2mr_htlc', chain: vec.chain, hash: c.hash, claim_pub: c.claim_pubkey,
      refund_locktime: c.refund_locktime, refund_pub: c.refund_pubkey });
    if (c.error) { eq('error' in got, true, c.name); eq(got.error === 'P2MR_KEY_MLDSA', false, c.name + ' old code'); refused++; continue; }
    if (c.p2mr_htlc_error) { eq(got, { error: c.p2mr_htlc_error }, c.name); mldsa++; continue; }
    eq([got.descriptor, got.script_pubkey, got.address], [c.descriptor, c.script_pubkey, c.address], c.name);
    made++;
  }
  eq([made, refused, mldsa], [18, 3, 21], 'p2mr counts');
}

// 3. Rescue file, BTC leg, deadlines
{
  const vec = load('tests/lightwallet/rescue_vectors.json');
  const chainOf = { bc: 'main', tb: 'test', bcrt: 'regtest' };

  for (const c of vec.valid) {
    const text = JSON.stringify(c.file);
    const s = call({ cmd: 'rescue_load', file: text });
    eq([s.btc_address, s.btx_address, s.btx_descriptor, s.sats, s.atoms, s.btc_refund_pub, s.btc_refund_key_ref],
      [c.file.btc.address, c.file.btx.address, c.file.btx.descriptor, amt(c.file.btc.sats), amt(c.file.btx.atoms),
       c.file.btc.refund_pub, c.file.btc.refund_key_ref], c.name + ' load');
    eq('secret' in s || 'refund_priv' in s, false, c.name + ' summary has no secret');
    // The vector text loads, but it is not the core's own text (other key order): since 0.2.2 the
    // read-back must be byte for byte what the core wrote.
    eq(call({ cmd: 'rescue_confirm', file: text, read_back: text }).error, 'RESCUE_MISMATCH', c.name + ' confirm needs own text');
    const f = c.file;
    if (c.create_error) {
      // 0.2.4: load-only. Creating the same lock again is refused; the reading paths stay open.
      const again = call({ cmd: 'rescue_create', terms: {
          chain: f.chain, maker_btc_claim_pub: f.btc.maker_claim_pub, maker_btx_refund_pub: f.btx.maker_refund_pub,
          btc_refund_height: f.btc.refund_height, btx_refund_height: f.btx.refund_height,
          sats: amt(f.btc.sats), atoms: amt(f.btx.atoms), min_depth: f.btx.min_depth },
        secret: f.secret, btc_refund_pub: f.btc.refund_pub, btc_refund_key_ref: f.btc.refund_key_ref,
        btx_claim_pub: f.btx.claim_pub, claim_key_ref: f.btx.claim_key_ref });
      eq(again, { error: c.create_error }, c.name + ' create refused');
      const funded = call({ cmd: 'rescue_with_funding', file: text, txid: '11'.repeat(32), vout: 0, value: '1000' });
      eq(typeof funded.file, 'string', c.name + ' with_funding on the old file');
      eq('error' in call({ cmd: 'rescue_load', file: funded.file }), false, c.name + ' reload');
      continue;
    }
    let r = call({ cmd: 'rescue_create', terms: {
        chain: f.chain, maker_btc_claim_pub: f.btc.maker_claim_pub, maker_btx_refund_pub: f.btx.maker_refund_pub,
        btc_refund_height: f.btc.refund_height, btx_refund_height: f.btx.refund_height,
        sats: amt(f.btc.sats), atoms: amt(f.btx.atoms), min_depth: f.btx.min_depth },
      secret: f.secret, btc_refund_pub: f.btc.refund_pub, btc_refund_key_ref: f.btc.refund_key_ref,
      btx_claim_pub: f.btx.claim_pub, claim_key_ref: f.btx.claim_key_ref });
    if (f.btc.funding) r = call({ cmd: 'rescue_with_funding', file: r.file, ...f.btc.funding, value: amt(f.btc.funding.value) });
    if (f.btx.lock) r = call({ cmd: 'rescue_with_lock', file: r.file, ...f.btx.lock });
    eq(JSON.parse(r.file, (k, v, ctx) => (typeof v === 'number' ? JSON.rawJSON(ctx.source) : v)), f, c.name + ' create');
    eq(call({ cmd: 'rescue_confirm', file: text, read_back: r.file }), { ok: true }, c.name + ' confirm');
    eq(call({ cmd: 'rescue_confirm', file: r.file, read_back: r.file + '\n' }).error, 'RESCUE_MISMATCH', c.name + ' confirm bytes');
    // A key twice (0.2.2, bonuz review): a second secret in front, a second key ref, an escaped twin.
    const twice = [
      r.file.replace('{', `{"secret":"${'ab'.repeat(32)}",`),
      r.file.replace('"btc":{', '"btc":{"refund_key_ref":"wallet:other",'),
      r.file.replace('{', `{"s\\u0065cret":"${'cd'.repeat(32)}",`),
    ];
    for (const [i, d] of twice.entries()) {
      eq(call({ cmd: 'rescue_load', file: d }).error, 'RESCUE_INVALID', `${c.name} key twice ${i}`);
      eq(call({ cmd: 'rescue_confirm', file: r.file, read_back: d }).error, 'RESCUE_MISMATCH', `${c.name} read-back key twice ${i}`);
    }
  }
  for (const c of vec.refused) {
    eq(call({ cmd: 'rescue_load', file: JSON.stringify(c.file) }).error, 'RESCUE_INVALID', c.name);
  }
  // 0.2.4: rescue_create refuses an ML-DSA key on either side of the BTX lock.
  eq(vec.create_refused.length, 2, 'create_refused count');
  for (const c of vec.create_refused) {
    const t = c.request.terms;
    eq(call({ cmd: 'rescue_create', ...c.request, terms: { ...t, sats: amt(t.sats), atoms: amt(t.atoms) } }),
      { error: c.expect }, c.name);
  }
  {
    const a = JSON.stringify(vec.valid[0].file), b = JSON.stringify(vec.valid[1].file);
    eq(call({ cmd: 'rescue_confirm', file: a, read_back: b }).error, 'RESCUE_MISMATCH', 'read-back mismatch');
  }
  let ms = 0, rs = 0;
  for (const c of vec.btc_scripts) {
    const got = call({ cmd: 'btc_htlc', chain: chainOf[c.hrp], hash: c.hash, claim_pub: c.claim_pub,
      refund_pub: c.refund_pub, refund_height: c.refund_height });
    if (c.error) { eq('error' in got, true, c.name); rs++; continue; }
    eq([got.script, got.address], [c.script, c.address], c.name);
    ms++;
  }
  eq([ms, rs], [14, 6], 'btc script counts');
  // Refunds: the core gives the sighash, the wallet signs (here: SwapNet's signature from the
  // vectors, DER without the 01 byte), the core verifies and builds exactly SwapNet's transaction.
  for (const c of vec.btc_refunds) {
    const file = JSON.stringify(vec.valid.find((v) => v.name === c.file).file);
    const q = { file, destination: c.destination, fee: amt(c.fee) };
    eq(call({ cmd: 'rescue_btc_refund_sighash', ...q }), { sighash: c.sighash }, c.name + ' sighash');
    const der = c.signature.slice(0, -2);
    eq(call({ cmd: 'rescue_btc_refund_finish', ...q, signature: der }), { tx: c.tx }, c.name + ' tx');
    eq(call({ cmd: 'rescue_btc_refund_finish', ...q, signature: c.signature }).error, 'BTC_SIGNATURE', c.name + ' with 01');
    eq(call({ cmd: 'rescue_btc_refund_finish', ...q, fee: String(Number(amt(c.fee)) + 1), signature: der }).error,
      'BTC_SIGNATURE', c.name + ' other fee');
    eq(call({ cmd: 'rescue_btc_refund_sighash', ...q, fee: Number(amt(c.fee)) }).error, 'JS_AMOUNT', c.name + ' fee as number');
  }
  for (const bad of ['', '01', '-1', '1.0', '1e3', ' 1', '18446744073709551616']) {
    const f = vec.valid.find((v) => v.file.btc.funding).file;
    eq(call({ cmd: 'rescue_btc_refund_sighash', file: JSON.stringify(f), destination: '0014' + '00'.repeat(20), fee: bad }).error,
      'JS_AMOUNT', `fee ${JSON.stringify(bad)}`);
  }
  for (const c of vec.plan) {
    const got = call({ cmd: 'plan', params: c.params, h_btc: c.h_btc, t_btc: c.t_btc, h_btx: c.h_btx, t_btx: c.t_btx });
    eq(got.ok === true, c.ok, c.name);
  }
  for (const c of vec.claim) {
    const got = call({ cmd: 'may_claim', params: c.params, verdict: c.verdict, t_btx: c.t_btx });
    eq(got.ok ? 'CLAIM' : got.error, c.expect, c.name);
  }
}

// 4. The request itself (0.2.2): strict JSON, size limit
{
  const raw = (text) => JSON.parse(callRaw(text)); // not logged: the big one would bloat the Hermes dump
  eq(call({ cmd: 'version' }), { core: 'btx-swap-core', protocol: 2 }, 'version');
  eq(raw('{"cmd":"bogus","cmd":"version"}').error, 'JS_INPUT', 'cmd twice');
  eq(raw('{"cmd":"version"} {}').error, 'JS_INPUT', 'trailing value');
  eq(raw('{"cmd":"decide","request":{"txid":"a","txid":"b"},"answers":[],"quorum":2}').error, 'JS_INPUT', 'nested key twice');
  const max = 32 * 1024 * 1024, pad = (len) => `{"cmd":"version","x":"${'a'.repeat(len - 24)}"}`;
  eq(pad(max).length, max, 'pad length');
  eq(raw(pad(max)), { core: 'btx-swap-core', protocol: 2 }, 'request at the limit');
  eq(raw(pad(max + 1)).error, 'JS_INPUT_TOO_LARGE', 'request over the limit');
  eq(call({ cmd: 'version' }), { core: 'btx-swap-core', protocol: 2 }, 'usable after a refused request');
}

// 5. Deadlines (0.2.3): T_btx of rescue_claim_check is the file's; heights only; a margin of at least 1
{
  const vec = load('tests/lightwallet/rescue_vectors.json');
  const v = vec.valid.find((x) => x.file.btx.lock);
  const t = Number(amt(v.file.btx.refund_height));
  const down = [{ operator: 'a', unavailable: 'timeout' }, { operator: 'b', unavailable: 'timeout' }];
  const base = { cmd: 'rescue_claim_check', file: JSON.stringify(v.file), answers: down, quorum: 2, params: 'lab' };
  const without = call(base);
  eq([without.claim, without.reason], [false, without.verdict?.code ?? "LOCK_*"], 'claim check without t_btx');
  eq(call({ ...base, t_btx: t }), without, 'claim check with the file T_btx');
  for (const other of [t - 1, t + 1, 0, 1_800_000_000]) {
    eq(call({ ...base, t_btx: other }).error, 'RESCUE_T_BTX', `claim check with t_btx ${other}`);
  }
  eq(call({ ...base, t_btx: String(t) }).error, 'JS_INPUT', 'claim check with t_btx as a string');
  const zero = { btc_spacing_s: 600, btx_spacing_s: 90, maker_window_s: 3600, claim_margin: 0, min_depth: 0 };
  const lockOk = (tip) => ({ ok: true, code: 'LOCK_OK', tip_max: tip });
  eq(call({ cmd: 'may_claim', params: zero, verdict: lockOk(1000), t_btx: 1000 }).error, 'CLAIM_DEADLINE', 'margin 0 at tip == T_btx');
  eq(call({ cmd: 'may_claim', params: zero, verdict: lockOk(900), t_btx: 1000 }).error, 'CLAIM_DEADLINE', 'margin 0 is refused');
  eq(call({ cmd: 'may_claim', params: { ...zero, claim_margin: 1 }, verdict: lockOk(999), t_btx: 1000 }), { ok: true }, 'margin 1, one block left');
  eq(call({ cmd: 'may_claim', params: { ...zero, claim_margin: 1 }, verdict: lockOk(1000), t_btx: 1000 }).error, 'CLAIM_DEADLINE', 'margin 1, none left');
  eq(call({ cmd: 'plan', params: zero, h_btc: 900000, t_btc: 900100, h_btx: 300000, t_btx: 300040 }).error, 'PLAN_DEADLINES', 'plan with margin 0');
  eq(call({ cmd: 'plan', params: { ...zero, claim_margin: 1 }, h_btc: 900000, t_btc: 900100, h_btx: 300000, t_btx: 300040 }), { ok: true }, 'plan with margin 1');
  eq(call({ cmd: 'may_claim', params: 'proposed_mainnet', verdict: lockOk(300000), t_btx: 1_800_000_000 }).error, 'CLAIM_DEADLINE', 'may_claim with a unix time');
}

// 6. BTX's ML-DSA-44 swap lock and the switch-off guard (0.2.5): key_profile, chain_state, mldsa_guard
{
  const pv = load('tests/lightwallet/p2mr_btxd_vectors.json');
  const chainOfHrp = { btxrt: 'regtest', btx: 'main', tbtx: 'test' };
  let built = 0, refused = 0;
  for (const c of pv.cases.filter((x) => !x.error)) {
    const req = { cmd: 'p2mr_htlc', chain: chainOfHrp[pv.hrp], hash: c.hash, claim_pub: c.claim_pubkey,
      refund_locktime: c.refund_locktime, refund_pub: c.refund_pubkey };
    const got = call({ ...req, key_profile: 'ml-dsa-44', chain_state: null });
    if (c.mldsa44 === 'LOCK') {
      eq([got.descriptor, got.address, got.script_pubkey], [c.descriptor, c.address, c.script_pubkey], c.name + ' as ml-dsa-44');
      built++;
    } else {
      eq(got, { error: c.mldsa44 }, c.name + ' as ml-dsa-44');
      refused++;
    }
    // The default profile, named or not, answers as 0.2.4 did.
    const def = call(req);
    eq(call({ ...req, key_profile: 'slh-dsa-128s' }), def, c.name + ' default profile named');
    if (c.mldsa44 === 'LOCK') {
      eq(call({ ...req, key_profile: 'ml-dsa-44' }), { error: 'CHAIN_STATE_REQUIRED' }, c.name + ' without chain_state');
      eq(call({ ...req, key_profile: 'ml-dsa-44', chain_state: { tip_height: 1, mldsa_disable_height: 0 } }), { error: 'BAD_CHAIN_STATE' }, c.name + ' bad chain_state');
    }
  }
  eq([built, refused], [16, 23], 'p2mr cases under ml-dsa-44');
  // A block height up to 499,999,999; from 500,000,000 on a unix time, refused under ml-dsa-44.
  const at = (t) => call({ cmd: 'p2mr_htlc', chain: 'regtest', hash: pv.cases[0].hash, claim_pub: pv.cases[0].claim_pubkey,
    refund_locktime: t, refund_pub: pv.cases[0].refund_pubkey, key_profile: 'ml-dsa-44', chain_state: null });
  eq(typeof at(499_999_999).descriptor, 'string', 'ml-dsa-44 at locktime 499999999');
  eq(at(500_000_000), { error: 'HTLC_KEY_PROFILE' }, 'ml-dsa-44 at locktime 500000000');
  // The profile is read first: a bad profile wins over a bad hash.
  const ml = pv.cases.find((x) => x.mldsa44 === 'LOCK');
  eq(call({ cmd: 'p2mr_htlc', chain: 'regtest', hash: 'zz', claim_pub: ml.claim_pubkey, refund_locktime: 5, refund_pub: ml.refund_pubkey, key_profile: 'x' }), { error: 'HTLC_KEY_PROFILE' }, 'profile before the hash');
  eq(call({ cmd: 'p2mr_htlc', chain: 'regtest', hash: 'zz', claim_pub: ml.claim_pubkey, refund_locktime: 5, refund_pub: ml.refund_pubkey, key_profile: 'ml-dsa-44' }), { error: 'JS_INPUT' }, 'a known profile, then the hash');
  // The default profile checks a chain state it is given, and uses none.
  const slhCase = pv.cases.find((x) => x.mldsa44 && x.claim_pubkey.length === 64 && x.refund_pubkey.length === 64);
  const slhReq = { cmd: 'p2mr_htlc', chain: 'regtest', hash: slhCase.hash, claim_pub: slhCase.claim_pubkey, refund_locktime: slhCase.refund_locktime, refund_pub: slhCase.refund_pubkey };
  eq(call({ ...slhReq, chain_state: { tip_height: 1, mldsa_disable_height: 0 } }), { error: 'BAD_CHAIN_STATE' }, 'default profile, bad chain state');
  eq(call({ ...slhReq, chain_state: { tip_height: 0, mldsa_disable_height: 960 } }), call(slhReq), 'default profile, chain state at the window');
  eq(call({ cmd: 'p2mr_htlc', chain: 'regtest', hash: '00', claim_pub: ml.claim_pubkey, refund_locktime: 5, refund_pub: ml.refund_pubkey, key_profile: 'ml-dsa-44' }).error, 'P2MR_HASH', 'a bad hash keeps its code under ml-dsa-44');

  const gv = load('tests/lightwallet/mldsa_guard_vectors.json');
  const want = (e) => (e === 'OK' ? { ok: true } : { error: e });
  for (const c of gv.chain_states) {
    const got = call({ cmd: 'mldsa_guard', act: 'reveal', chain_state: c.chain_state });
    if (typeof c.expect === 'string') eq(got, { error: c.expect }, 'chain state: ' + c.name);
    else eq(got.error === 'BAD_CHAIN_STATE', false, 'chain state: ' + c.name);
  }
  for (const c of gv.new_lock) {
    eq(call({ cmd: 'mldsa_guard', act: 'new_lock', refund_height: c.refund_height, chain_state: c.chain_state }), want(c.expect), 'new lock: ' + c.name);
    const lock = call({ cmd: 'p2mr_htlc', chain: 'regtest', hash: ml.hash, claim_pub: ml.claim_pubkey, refund_locktime: c.refund_height,
      refund_pub: ml.refund_pubkey, key_profile: 'ml-dsa-44', chain_state: c.chain_state });
    eq(c.expect === 'OK' ? typeof lock.descriptor : lock, c.expect === 'OK' ? 'string' : { error: c.expect }, 'p2mr_htlc new lock: ' + c.name);
  }
  for (const c of gv.reveal) eq(call({ cmd: 'mldsa_guard', act: 'reveal', chain_state: c.chain_state }), want(c.expect), 'reveal: ' + c.name);
  eq(call({ cmd: 'mldsa_guard', act: 'reveal' }), { error: 'CHAIN_STATE_REQUIRED' }, 'guard without chain_state');
  eq(call({ cmd: 'mldsa_guard', act: 'claim', chain_state: null }), { error: 'JS_INPUT' }, 'guard with an unknown act');
  eq(call({ cmd: 'mldsa_guard', act: 'new_lock', chain_state: null }), { error: 'JS_INPUT' }, 'new_lock without refund_height');

  const rv = load('tests/lightwallet/rescue_vectors.json');
  const amounts = (q) => ({ ...q, terms: { ...q.terms, sats: amt(q.terms.sats), atoms: amt(q.terms.atoms) } });
  eq(rv.create_mldsa44.length, 13, 'create_mldsa44 count');
  for (const c of rv.create_mldsa44) {
    const got = call({ cmd: 'rescue_create', ...amounts(c.request) });
    if (c.expect.error) eq(got, { error: c.expect.error }, c.name);
    else {
      eq([got.summary?.btx_descriptor, got.summary?.btx_address], [c.expect.btx_descriptor, c.expect.btx_address], c.name);
      eq(call({ cmd: 'rescue_load', file: got.file }).btx_descriptor, c.expect.btx_descriptor, c.name + ' loads again');
    }
  }

  // The reveal guard asks for a chain state for a lock with an ML-DSA key; an SLH-DSA lock keeps its answer.
  const down = [{ operator: 'a', unavailable: 'timeout' }, { operator: 'b', unavailable: 'timeout' }];
  const mlFile = JSON.stringify(rv.valid.find((x) => x.name === 'test, ML-DSA keys').file);
  const base = { cmd: 'rescue_claim_check', file: mlFile, answers: down, quorum: 2, params: 'lab' };
  eq(call(base), { error: 'CHAIN_STATE_REQUIRED' }, 'ML-DSA lock: claim check without chain_state');
  eq(call({ ...base, chain_state: { tip_height: 1, mldsa_disable_height: 0 } }), { error: 'BAD_CHAIN_STATE' }, 'ML-DSA lock: bad chain_state');
  const open = call({ ...base, chain_state: null });
  eq([open.claim, typeof open.reason], [false, 'string'], 'ML-DSA lock: claim check with null');
  eq(call({ ...base, chain_state: { tip_height: 100, mldsa_disable_height: null } }), open, 'ML-DSA lock: no disable height');
  const slhFile = JSON.stringify(rv.valid.find((x) => x.file.btx.lock && x.file.btx.claim_pub.length === 64).file);
  const slh = { ...base, file: slhFile };
  eq(call({ ...slh, chain_state: { tip_height: 0, mldsa_disable_height: 960 } }), call(slh), 'SLH-DSA lock: chain state changes nothing');
  eq(call({ ...slh, chain_state: 'x' }), { error: 'BAD_CHAIN_STATE' }, 'SLH-DSA lock: a bad chain state is still refused');
}

if (fails.length) {
  console.error(fails.slice(0, 20).join('\n'));
  console.error(`FAIL ${fails.length} of ${n}`);
  process.exit(1);
}
if (process.env.DUMP) writeFileSync(process.env.DUMP, JSON.stringify(log));
console.log(`ok ${n} checks`);
