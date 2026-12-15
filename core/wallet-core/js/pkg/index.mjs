// btx-swap-core for JavaScript. Plain JS (wasm2js output of the Rust core), no native code,
// no WebAssembly, no TextEncoder/TextDecoder (Hermes has no TextDecoder), no dependencies.
//
// One function: call(request) -> answer. Requests and answers are JSON objects; a refusal is
// {error: CODE}. The commands are documented in ../src/lib.rs and index.d.ts.
import * as core from './core.mjs';

function utf8Encode(s) {
  const out = [];
  for (let i = 0; i < s.length; i++) {
    let c = s.charCodeAt(i);
    if (c >= 0xd800 && c <= 0xdbff && i + 1 < s.length) {
      const d = s.charCodeAt(i + 1);
      if (d >= 0xdc00 && d <= 0xdfff) {
        c = 0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00);
        i++;
      }
    }
    if (c >= 0xd800 && c <= 0xdfff) c = 0xfffd; // lone surrogate
    if (c < 0x80) out.push(c);
    else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
    else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
    else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
  }
  return Uint8Array.from(out);
}

// The core only ever writes valid UTF-8 (it comes from a Rust String).
function utf8Decode(b) {
  let s = '';
  for (let i = 0; i < b.length; ) {
    const x = b[i++];
    let c;
    if (x < 0x80) c = x;
    else if (x < 0xe0) c = ((x & 31) << 6) | (b[i++] & 63);
    else if (x < 0xf0) c = ((x & 15) << 12) | ((b[i++] & 63) << 6) | (b[i++] & 63);
    else c = ((x & 7) << 18) | ((b[i++] & 63) << 12) | ((b[i++] & 63) << 6) | (b[i++] & 63);
    s += String.fromCodePoint(c);
  }
  return s;
}

// Largest request in UTF-8 bytes (MAX_INPUT in ../src/lib.rs).
const MAX_INPUT = 32 * 1024 * 1024;
const TOO_LARGE = '{"error":"JS_INPUT_TOO_LARGE"}';

// After any exception inside the module (a trap: out of memory, or a bug) its state is unknown and
// it cannot even wipe its buffers any more. From then on every call throws CORE_BROKEN; only a new
// JS context (app restart) loads a fresh module.
let broken = null;

function brokenError() {
  const e = new Error('CORE_BROKEN');
  e.cause = broken;
  return e;
}

/** Raw form: a JSON string in, a JSON string out (what the differential tests compare). */
export function callRaw(text) {
  if (broken) throw brokenError();
  const bytes = utf8Encode(text);
  if (bytes.length > MAX_INPUT) return TOO_LARGE;
  let answer;
  try {
    const ptr = core.input(bytes.length);
    if (ptr === 0) {
      answer = TOO_LARGE;
    } else {
      new Uint8Array(core.memory.buffer, ptr, bytes.length).set(bytes);
      const n = core.run(bytes.length);
      const at = core.output();
      answer = utf8Decode(new Uint8Array(core.memory.buffer, at, n));
    }
    core.clear(); // the buffers may have held the secret or the refund key
  } catch (e) {
    broken = e;
  } finally {
    bytes.fill(0);
  }
  if (broken) throw brokenError();
  return answer;
}

/** call({cmd: ..., ...}) -> answer object, or {error: CODE}. */
export function call(request) {
  return JSON.parse(callRaw(JSON.stringify(request)));
}
