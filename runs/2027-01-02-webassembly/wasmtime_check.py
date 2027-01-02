"""Runs every test and kernel as WebAssembly in wasmtime (pip install wasmtime): a second engine and a second WASI host.
Usage, from the project root: python3 runs/2027-01-02-webassembly/wasmtime_check.py"""
import glob, os, subprocess, tempfile, wasmtime as W
ok = bad = 0
eng = W.Engine()
with tempfile.TemporaryDirectory() as d:
    for f in sorted(glob.glob("tests/run/*.opt") + glob.glob("tests/wasm/*.opt")):
        h = dict(l[4:].rstrip("\n").split(": ", 1) for l in open(f) if l.startswith("//! "))
        if "hangs" in h: continue
        subprocess.run(["compiler/target/release/optimal", "build", f, "--target=wasm32", "-o", d + "/x.wasm"], check=True)
        st = W.Store(eng); c = W.WasiConfig(); c.stdout_file = d + "/out"; c.stderr_file = d + "/err"; open(d + "/in", "w").write(h.get("in", "")); c.stdin_file = d + "/in"; st.set_wasi(c)
        l = W.Linker(eng); l.define_wasi(); i = l.instantiate(st, W.Module(eng, open(d + "/x.wasm", "rb").read())); code = None
        try: i.exports(st)["_start"](st)
        except W.ExitTrap as e: code = e.code
        except Exception as e: code = str(e)[:200]
        out = open(d + "/out").read().rstrip("\n")
        if (code, out) == (int(h.get("exit", 0)), h["out"]) and h.get("err", "") in open(d + "/err").read(): ok += 1
        else: bad += 1; print("WRONG", f, code, out[:200])
print(f"{ok} right, {bad} wrong")
