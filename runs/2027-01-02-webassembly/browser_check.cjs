// Runs the kernels in Chromium with web/optimal.mjs, served from the project root. Usage: node browser_check.cjs DIR_WITH_MODULES
const http = require("http"), fs = require("fs"), path = require("path"), { chromium } = require("playwright");
const dir = path.resolve(process.argv[2]), types = { ".mjs": "text/javascript", ".wasm": "application/wasm", ".html": "text/html" };
const server = http.createServer((q, r) => { const f = q.url === "/" ? null : q.url.endsWith(".wasm") ? dir + "/" + path.basename(q.url) : "web/" + path.basename(q.url);
  r.writeHead(200, { "content-type": f ? types[path.extname(f)] : "text/html" }); r.end(f ? fs.readFileSync(f) : "<!doctype html>"); });
server.listen(0, "127.0.0.1", async () => {
  const b = await chromium.launch(), p = await b.newPage(); await p.goto(`http://127.0.0.1:${server.address().port}/`);
  console.log("Chromium", b.version());
  for (const k of ["blur", "chase", "matmul", "sha256", "sieve", "spmv"]) console.log(k, await p.evaluate(async (k) => {
    const { run } = await import("/optimal.mjs"); const r = run(await WebAssembly.compileStreaming(fetch(`/${k}.wasm`))); return [r.code, new TextDecoder().decode(r.output).trim(), new TextDecoder().decode(r.error)].join(" | "); }, k));
  await b.close(); server.close();
});
