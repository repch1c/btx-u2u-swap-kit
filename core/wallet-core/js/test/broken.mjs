// index.mjs around a module that refuses or traps (0.2.2). A trap cannot be caused from outside any
// more, so this runs pkg/index.mjs against stand-in modules with the same four exports.
// Run: node test/broken.mjs
import { readFileSync } from 'node:fs';

const source = readFileSync(new URL('../pkg/index.mjs', import.meta.url), 'utf8');
const wrap = async (core) => {
  const url = 'data:text/javascript,' + encodeURIComponent(core);
  return import('data:text/javascript,' + encodeURIComponent(source.replace("'./core.mjs'", JSON.stringify(url))));
};
let n = 0;
const fails = [];
const ok = (cond, name) => { n++; if (!cond) fails.push(name); };
const throwsBroken = (f) => { try { f(); return false; } catch (e) { return e.message === 'CORE_BROKEN'; } };

// A module that answers {"ok":true}, counts clear() and can be told to trap in one export.
const fake = (trapIn, ptr = 8) => `
  export const memory = { buffer: new ArrayBuffer(64) };
  export let clears = 0, calls = 0;
  const answer = new TextEncoder().encode('{"ok":true}');
  export function input(len) { calls++; if (${JSON.stringify(trapIn)} === 'input' && calls > 1) throw new Error('abort'); return ${ptr}; }
  export function run(len) { if (${JSON.stringify(trapIn)} === 'run' && calls > 1) throw new Error('abort'); new Uint8Array(memory.buffer, 32, answer.length).set(answer); return answer.length; }
  export function output() { return 32; }
  export function clear() { clears++; if (${JSON.stringify(trapIn)} === 'clear' && calls > 1) throw new Error('abort'); }
`;

for (const where of ['input', 'run', 'clear']) {
  const m = await wrap(fake(where));
  ok(m.callRaw('{}') === '{"ok":true}', `${where}: first call answers`);
  ok(throwsBroken(() => m.callRaw('{}')), `${where}: trap gives CORE_BROKEN`);
  ok(throwsBroken(() => m.callRaw('{}')), `${where}: stays broken`);
  ok(throwsBroken(() => m.call({ cmd: 'version' })), `${where}: call() too`);
  try { m.callRaw('{}'); } catch (e) { ok(e.cause && e.cause.message === 'abort', `${where}: cause is the trap`); }
}

{
  const m = await wrap(fake('none', 0));
  ok(m.callRaw('{"cmd":"version"}') === '{"error":"JS_INPUT_TOO_LARGE"}', 'input 0: refused');
  ok(m.callRaw('{"cmd":"version"}') === '{"error":"JS_INPUT_TOO_LARGE"}', 'input 0: not broken');
}

if (fails.length) {
  console.error(fails.join('\n'));
  console.error(`FAIL ${fails.length} of ${n}`);
  process.exit(1);
}
console.log(`ok ${n} checks`);
