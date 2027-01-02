// Runs modules in Chromium with web/optimal.mjs, each in a fresh page, 7 times in turns. Prints the median milliseconds and the checksums.
// Usage, from the project root: node browser_check.cjs DIR   (modules named PROGRAM.BUILD.wasm)
const http = require("http"), fs = require("fs"), path = require("path"), { chromium } = require("playwright");
const dir = path.resolve(process.argv[2]), types = { ".mjs": "text/javascript", ".wasm": "application/wasm" };
const server = http.createServer((q, r) => { const u = q.url, f = u === "/" ? null : u.endsWith(".wasm") ? dir + "/" + path.basename(u) : "web/" + path.basename(u);
  r.writeHead(200, { "content-type": f ? types[path.extname(f)] : "text/html", "cache-control": "no-store" }); r.end(f ? fs.readFileSync(f) : "<!doctype html>"); });
server.listen(0, "127.0.0.1", async () => {
  const b = await chromium.launch(); console.log("Chromium", b.version());
  const all = fs.readdirSync(dir).filter((f) => f.endsWith(".wasm")).sort(), t = {}, sums = {};
  for (let r = 0; r < 7; r++) for (const f of all) {
    const c = await b.newContext(), p = await c.newPage(); await p.goto(`http://127.0.0.1:${server.address().port}/`);
    const [ns, sum] = (await p.evaluate(async (f) => { const { run } = await import("/optimal.mjs"); return new TextDecoder().decode(run(await WebAssembly.compileStreaming(fetch("/" + f))).output); }, f)).trim().split(" ");
    (t[f] ??= []).push(ns / 1e6); (sums[f.split(".")[0]] ??= new Set()).add(sum); await c.close();
  }
  for (const f of all) console.log(f.padEnd(28), t[f].sort((x, y) => x - y)[3].toFixed(2));
  for (const k in sums) if (sums[k].size !== 1) console.log("DIFFERENT RESULTS", k, [...sums[k]]);
  await b.close(); server.close();
});
