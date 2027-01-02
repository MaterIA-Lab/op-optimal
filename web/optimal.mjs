// Runs a module made by `optimal build --target=wasm32`, in a browser or in Node. No dependencies.
//
//   const { code, output, error } = run(await WebAssembly.compile(bytes), { input });
//
// The module needs at most four functions of WASI preview 1: fd_write, fd_read, clock_time_get and
// proc_exit. This file provides them. Any other WASI host will do as well.

class Exit { constructor(code) { this.code = code; } }
const BAD_FILE = 8;

/** Runs the program to its end.
 *  @param {WebAssembly.Module} module
 *  @param {{input?: Uint8Array, write?: (fd: number, bytes: Uint8Array) => void}} [options]
 *    `input` is what the program reads from file 0. `write` gets a copy of each piece it writes to file 1
 *    (output) or 2 (messages); without it, the pieces are collected and returned.
 *  @returns {{code: number, output: Uint8Array, error: Uint8Array}} `code` is 101 after a failed check. */
export function run(module, { input = new Uint8Array(0), write } = {}) {
  const pieces = { 1: [], 2: [] };
  const emit = write ?? ((fd, bytes) => pieces[fd].push(bytes));
  let memory, at = 0;
  const words = () => new DataView(memory.buffer);
  // One buffer per call, which is all that the compiler asks for, but any number is allowed.
  const buffers = function* (list, count) { const v = words(); for (let i = 0; i < count; i++) yield new Uint8Array(memory.buffer, v.getUint32(list + 8 * i, true), v.getUint32(list + 8 * i + 4, true)); };
  const wasi = {
    fd_write(fd, list, count, result) {
      if (fd !== 1 && fd !== 2) return BAD_FILE;
      let n = 0;
      for (const b of buffers(list, count)) { emit(fd, b.slice()); n += b.length; }
      words().setUint32(result, n, true); return 0;
    },
    fd_read(fd, list, count, result) {
      if (fd !== 0) return BAD_FILE;
      let n = 0;
      for (const b of buffers(list, count)) { const part = input.subarray(at, at + b.length); b.set(part); at += part.length; n += part.length; }
      words().setUint32(result, n, true); return 0;
    },
    clock_time_get(id, precision, result) { words().setBigUint64(result, BigInt(Math.round(performance.now() * 1e6)), true); return 0; },
    proc_exit(code) { throw new Exit(code); },
  };
  const { exports } = new WebAssembly.Instance(module, { wasi_snapshot_preview1: wasi });
  memory = exports.memory;
  let code;
  try { exports._start(); } catch (e) { if (!(e instanceof Exit)) throw e; code = e.code; }
  return { code, output: join(pieces[1]), error: join(pieces[2]) };
}

function join(parts) {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0)); let at = 0;
  for (const p of parts) { all.set(p, at); at += p.length; }
  return all;
}
