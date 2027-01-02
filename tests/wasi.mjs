// node tests/wasi.mjs MODULE.wasm: runs it with the WASI of Node instead of web/optimal.mjs. The modules must not
// depend on our own host.
import { readFileSync } from "node:fs";
import { WASI } from "node:wasi";
const wasi = new WASI({ version: "preview1", returnOnExit: true });
const { instance } = await WebAssembly.instantiate(readFileSync(process.argv[2]), { wasi_snapshot_preview1: wasi.wasiImport });
const code = wasi.start(instance);
if (code < 0 || code > 255) throw new Error(`exit code ${code} is not a byte`);
process.exit(code);
