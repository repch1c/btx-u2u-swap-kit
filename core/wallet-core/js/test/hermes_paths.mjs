// The index.mjs paths that test/hermes.mjs cannot replay, on Hermes (0.2.2+):
//  1. the size limit with the real core: a request at 32 MiB is answered, one byte more is
//     JS_INPUT_TOO_LARGE, and the core answers normally afterwards (not in the recorded dumps:
//     vectors.mjs keeps these big requests out of DUMP);
//  2. CORE_BROKEN around stand-in modules that trap in input, run or clear (as test/broken.mjs on
//     Node; a trap cannot be caused from outside the real module), and an input() of 0.
// Run: node test/hermes_paths.mjs <hermes binary>   (after build.sh or with the released package)
import { readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';

const hermes = process.argv[2];
if (!hermes) { console.error('usage: node test/hermes_paths.mjs <hermes binary>'); process.exit(2); }
const pkg = (f) => readFileSync(new URL(`../target/pkg/${f}`, import.meta.url), 'utf8');
const EXPORTS = ['memory', 'clear', 'input', 'output', 'run'];
let core = pkg('core.mjs');
for (const name of EXPORTS) {
  const line = `export var ${name} = retasmFunc.${name};`;
  if (!core.includes(line)) throw new Error(`core.mjs: missing ${line}`);
  core = core.replace(line, '');
}
const index = pkg('index.mjs').replace("import * as core from './core.mjs';", '').replace(/^export function /gm, 'function ');
if (/^\s*(import|export)\b/m.test(core + index)) throw new Error('module syntax left after bundling');

const CHECK = `var n = 0, bad = 0;
function ok(c, name) { n++; if (!c) { bad++; print('FAIL ' + name); } }
function throwsBroken(f) { try { f(); return false; } catch (e) { return e.message === 'CORE_BROKEN'; } }
`;
const DONE = `print((bad ? 'FAIL ' + bad + ' of ' : 'ok ') + n + ' checks');\n`;

// 1. real core, size limit
const real = `var core = (function () {\n${core}\nreturn { ${EXPORTS.map((x) => `${x}: retasmFunc.${x}`).join(', ')} };\n})();
${index}
${CHECK}
var V = '{"core":"btx-swap-core","protocol":2}', max = 32 * 1024 * 1024;
function pad(len) { return '{"cmd":"version","x":"' + 'a'.repeat(len - 24) + '"}'; }
ok(callRaw('{"cmd":"version"}') === V, 'version');
ok(pad(max).length === max, 'pad length');
ok(callRaw(pad(max)) === V, 'request at the limit is answered');
ok(callRaw(pad(max + 1)) === '{"error":"JS_INPUT_TOO_LARGE"}', 'one byte over the limit is refused');
// 2-byte UTF-8 characters: under the limit in UTF-16 length, over it in UTF-8 bytes
ok(callRaw('{"cmd":"version","x":"' + '\\u00e9'.repeat(max / 2) + '"}') === '{"error":"JS_INPUT_TOO_LARGE"}', 'limit counts UTF-8 bytes');
ok(callRaw('{"cmd":"version"}') === V, 'usable after the refusals');
ok(JSON.stringify(call({ cmd: 'version' })) === V, 'call() too');
ok(callRaw('{"cmd":"version","cmd":"version"}') === '{"error":"JS_INPUT"}', 'key twice');
${DONE}`;

// 2. stand-in modules (the same four exports), as test/broken.mjs
const fake = (trapIn, ptr) => `var core = (function () {
  var memory = { buffer: new ArrayBuffer(64) }, calls = 0, answer = [123, 34, 111, 107, 34, 58, 116, 114, 117, 101, 125];
  return {
    memory: memory,
    input: function (len) { calls++; if (${JSON.stringify(trapIn)} === 'input' && calls > 1) throw new Error('abort'); return ${ptr}; },
    run: function (len) { if (${JSON.stringify(trapIn)} === 'run' && calls > 1) throw new Error('abort'); new Uint8Array(memory.buffer, 32, answer.length).set(answer); return answer.length; },
    output: function () { return 32; },
    clear: function () { if (${JSON.stringify(trapIn)} === 'clear' && calls > 1) throw new Error('abort'); },
  };
})();`;
const brokenCase = (where) => `${fake(where, 8)}
${index}
${CHECK}
ok(callRaw('{}') === '{"ok":true}', '${where}: first call answers');
ok(throwsBroken(function () { callRaw('{}'); }), '${where}: trap gives CORE_BROKEN');
ok(throwsBroken(function () { callRaw('{}'); }), '${where}: stays broken');
ok(throwsBroken(function () { call({ cmd: 'version' }); }), '${where}: call() too');
try { callRaw('{}'); } catch (e) { ok(e.cause && e.cause.message === 'abort', '${where}: cause is the trap'); }
${DONE}`;
const zero = `${fake('none', 0)}
${index}
${CHECK}
ok(callRaw('{"cmd":"version"}') === '{"error":"JS_INPUT_TOO_LARGE"}', 'input 0: refused');
ok(callRaw('{"cmd":"version"}') === '{"error":"JS_INPUT_TOO_LARGE"}', 'input 0: not broken');
${DONE}`;

const out = new URL('../target/', import.meta.url).pathname;
let failed = 0, total = 0;
for (const [name, src] of [['size limit (real core)', real], ['trap in input', brokenCase('input')], ['trap in run', brokenCase('run')],
  ['trap in clear', brokenCase('clear')], ['input 0', zero]]) {
  const path = `${out}hermes_paths.js`;
  writeFileSync(path, src);
  const r = spawnSync(hermes, [path], { encoding: 'utf8', maxBuffer: 1 << 26 });
  const line = (r.stdout + r.stderr).trim();
  console.log(`${name}: ${line}`);
  const m = /^ok (\d+) checks$/m.exec(r.stdout);
  if (r.status !== 0 || !m) failed++; else total += Number(m[1]);
}
console.log(failed ? `FAIL (${failed} parts)` : `ok ${total} checks on Hermes`);
process.exit(failed ? 1 : 0);
