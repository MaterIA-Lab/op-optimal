// node web/run.mjs MODULE.wasm: runs it with the standard input, output and exit code of this process.
import { readFileSync, writeSync } from "node:fs";
import { run } from "./optimal.mjs";

const file = process.argv[2];
if (!file) { console.error("usage: node web/run.mjs MODULE.wasm"); process.exit(2); }
let input = new Uint8Array(0);
if (!process.stdin.isTTY) try { input = readFileSync(0); } catch { /* no input */ }
const all = (fd, bytes) => { for (let at = 0; at < bytes.length;) at += writeSync(fd, bytes, at); };
process.exit(run(new WebAssembly.Module(readFileSync(file)), { input, write: all }).code);
