// run.mjs -- (S5) the float corpus as wasm32 in Node (docs/FLOAT.md)
//
//   node tools/floatcorpus/run.mjs [SCALE] [FILE.wasm]
//
// FILE: tools/floatcorpus/target/wasm32-unknown-unknown/release/floatcorpus.wasm by default, built
// with `cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown` in
// tools/floatcorpus.  Prints the report of script::fpu::corpus(SCALE); exit code 1 when a bit
// differs or the probe fails.  The module needs nothing from JavaScript; should a runtime function
// ask for something, the stub below says which.
import { readFileSync } from 'node:fs';

const scale = Number(process.argv[2] ?? 1);
const file = process.argv[3] ?? new URL('./target/wasm32-unknown-unknown/release/floatcorpus.wasm', import.meta.url);
const module = await WebAssembly.compile(readFileSync(file));
const imports = {};
for (const imp of WebAssembly.Module.imports(module)) {
  imports[imp.module] ??= {};
  if (imp.kind === 'function') {
    imports[imp.module][imp.name] = () => { throw new Error(`floatcorpus: the module called ${imp.module}.${imp.name}`); };
  }
}
const { exports } = await WebAssembly.instantiate(module, imports);
const t0 = performance.now();
const len = exports.corpus(scale);
const ms = Math.round(performance.now() - t0);
const text = new TextDecoder().decode(new Uint8Array(exports.memory.buffer, exports.text_ptr(), len));
process.stdout.write(`${text.trimEnd()}  (${ms} ms, wasm32 in Node ${process.version})\n`);
process.exitCode = exports.failed() ? 1 : 0;
