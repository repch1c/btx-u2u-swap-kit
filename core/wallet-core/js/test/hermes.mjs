// Replay recorded requests on Hermes (React Native's engine) and compare byte for byte.
// The package is bundled into one plain script (Hermes CLI has no modules and no file I/O).
//
//   DUMP=/tmp/v.json node test/vectors.mjs          # requests + answers that pass the vectors
//   DUMP=/tmp/d.json node test/diff.mjs 6000 1125   # requests + NATIVE Rust answers
//   node test/hermes.mjs /path/to/hermes /tmp/v.json /tmp/d.json
import { readFileSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';

const [hermes, ...caseFiles] = process.argv.slice(2);
if (!hermes || !caseFiles.length) {
  console.error('usage: node test/hermes.mjs <hermes binary> <cases.json>...');
  process.exit(2);
}
const pkg = (f) => readFileSync(new URL(`../target/pkg/${f}`, import.meta.url), 'utf8');

const EXPORTS = ['memory', 'clear', 'input', 'output', 'run'];
let core = pkg('core.mjs');
for (const name of EXPORTS) {
  const line = `export var ${name} = retasmFunc.${name};`;
  if (!core.includes(line)) throw new Error(`core.mjs: missing ${line}`);
  core = core.replace(line, '');
}
let index = pkg('index.mjs').replace("import * as core from './core.mjs';", '').replace(/^export function /gm, 'function ');
for (const [name, src] of [['core.mjs', core], ['index.mjs', index]]) {
  if (/^\s*(import|export)\b/m.test(src)) throw new Error(`${name}: module syntax left after bundling`);
}

const out = new URL('../target/', import.meta.url).pathname;
let total = 0;
for (const file of caseFiles) {
  const cases = readFileSync(file, 'utf8');
  total += JSON.parse(cases).length;
  const bundle = `var core = (function () {\n${core}\nreturn { ${EXPORTS.map((n) => `${n}: retasmFunc.${n}`).join(', ')} };\n})();\n${index}
var CASES = JSON.parse(${JSON.stringify(cases)});
var bad = 0, t0 = Date.now(), per = {};
for (var i = 0; i < CASES.length; i++) {
  var m = /"cmd":"(\\w+)"/.exec(CASES[i][0]), cmd = m ? m[1] : '?', t = Date.now();
  var got = callRaw(CASES[i][0]);
  var p = per[cmd] || (per[cmd] = [0, 0, 0]); p[0]++; p[1] += Date.now() - t; p[2] = Math.max(p[2], Date.now() - t);
  if (got !== CASES[i][1]) { if (bad++ < 5) print('DIFF #' + i + '\\n in:  ' + CASES[i][0].slice(0, 200) + '\\n hermes: ' + got.slice(0, 200) + '\\n want:   ' + CASES[i][1].slice(0, 200)); }
}
print(Object.keys(per).sort().map(function (k) { return k + ' ' + per[k][0] + 'x avg ' + (per[k][1] / per[k][0]).toFixed(1) + ' ms max ' + per[k][2]; }).join('\\n'));
print('hermes: ' + CASES.length + ' cases, ' + bad + ' differences, ' + (Date.now() - t0) + ' ms');
`;
  const path = `${out}hermes_bundle.js`;
  writeFileSync(path, bundle);
  const r = spawnSync(hermes, [path], { encoding: 'utf8', maxBuffer: 1 << 28 });
  process.stdout.write(`${file}: ${r.stdout}${r.stderr}`);
  if (r.status !== 0 || !/ 0 differences/.test(r.stdout)) process.exitCode = 1;
}
console.log(process.exitCode ? 'FAIL' : `ok: ${total} recorded answers reproduced on Hermes`);
