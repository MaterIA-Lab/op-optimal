#!/usr/bin/env python3
"""Runs every test in run/ (compile, execute, compare), fail/ (must be rejected) and the programs
in docs/*.md, in parallel. All but those of fail/ also run as WebAssembly, in Node; the tests in wasm/ only run so.
WASM=0 leaves WebAssembly out."""
import glob, json, os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
D = os.path.dirname(os.path.abspath(__file__)); OPT = os.environ.get("OPTIMAL") or os.path.join(D, "../compiler/target/release/optimal")
WASM = os.environ.get("WASM") != "0"
def wasm(f, h, d):
    """Builds `f` for WebAssembly, as usual, with every branch flattened and loops that hand back at once, and
    with some of those loops counted as long. Runs it in our host and in Node's."""
    for extra, host in ([], "../web/run.mjs"), (["--all-branches", "--hand-back=1"], "../web/run.mjs"), (["--hand-back=3"], "wasi.mjs"):
        how = " ".join(["wasm32", *extra, host])
        c = subprocess.run([OPT, "build", f, "-o", d + "/x.wasm", "--target=wasm32", *extra], capture_output=True, text=True, timeout=60)
        if c.returncode: return f"{how}: {c.stdout[:300]}{c.stderr[:300]}"
        try: p = subprocess.run(["node", os.path.join(D, host), d + "/x.wasm"], capture_output=True, text=True, input=h.get("in", ""), timeout=1.5 if "hangs" in h else 30)
        except subprocess.TimeoutExpired:
            if "hangs" in h: continue
            return f"{how}: timeout"
        if "hangs" in h: return f"{how}: finished with {p.returncode}: {p.stderr[:300]}"
        if (p.returncode, p.stdout.rstrip("\n")) != (int(h.get("exit", 0)), h["out"]) or h.get("err", "") not in p.stderr: return f"{how}: exit {p.returncode}, {p.stdout[:300]!r}, {p.stderr[:300]!r}"
def head(f): return dict(l[4:].rstrip("\n").split(": ", 1) for l in open(f) if l.startswith("//! "))
def one(f):
    h = head(f); name = os.path.relpath(f, D)
    with tempfile.TemporaryDirectory() as d:
        c = subprocess.run([OPT, "build", f, "-o", d + "/x", "--json"], capture_output=True, text=True, timeout=60)
        if "error" in h:  # rejected, and for the reason the test is about
            got = json.loads(c.stdout).get("errors", []) if c.returncode == 1 else []
            return name, None if any(e["code"] == h["error"] and h["says"] in e["message"] and h.get("note", "") in "\n".join(e["notes"]) for e in got) else f"wanted {h['error']} {h['says']!r}, got {c.stdout[:300]}{c.stderr[:300]}"
        if c.returncode: return name, c.stdout[:500] + c.stderr[:500]
        if WASM:
            e = wasm(f, h, d)
            if e or name.startswith("wasm"): return name, e
        if "hangs" in h:  # must still be running: neither finished nor killed by a fault
            try: return name, f"finished with {subprocess.run([d + '/x'], capture_output=True, timeout=1).returncode}"
            except subprocess.TimeoutExpired: return name, None
        p = subprocess.run([d + "/x"], capture_output=True, text=True, input=h.get("in", ""), timeout=20)
        if p.returncode != int(h.get("exit", 0)): return name, f"exit {p.returncode}: {p.stderr}"
        if p.stdout.rstrip("\n") != h["out"]: return name, f"wanted {h['out']!r}, got {p.stdout!r}"
        if h.get("err", "") not in p.stderr: return name, f"stderr {p.stderr!r}"
        # `optimal fuse` prints a program that does the same. `//! fuse:` is a text that it must contain.
        c = subprocess.run([OPT, "fuse", f], capture_output=True, text=True, timeout=60); open(d + "/fused.opt", "w").write(c.stdout)
        if c.returncode or h.get("fuse", "") not in c.stdout: return name, f"optimal fuse: {c.stdout[:500]}{c.stderr[:300]}"
        for g, extra in (d + "/fused.opt", ["--no-fuse"]), (f, ["--no-fuse"]):
            c = subprocess.run([OPT, "build", g, "-o", d + "/y", *extra], capture_output=True, text=True, timeout=60)
            if c.returncode: return name, f"{os.path.basename(g)} --no-fuse: {c.stderr[:300]}"
            q = subprocess.run([d + "/y"], capture_output=True, text=True, input=h.get("in", ""), timeout=20); os.remove(d + "/y")
            if (q.stdout, q.returncode) != (p.stdout, p.returncode): return name, f"{os.path.basename(g)} --no-fuse: exit {q.returncode}, {q.stdout[:300]!r}"
        for n in range(1, int(h.get("stress", 0)) + 1):  # the same with values placed at random, and every branch flattened that can be
            c = subprocess.run([OPT, "build", f, "-o", f"{d}/x{n}", f"--stress-alloc={n}", *["--all-branches"] * (n % 2)], capture_output=True, text=True, timeout=60)
            if c.returncode: return name, f"--stress-alloc={n}: {c.stderr[:300]}"
            q = subprocess.run([f"{d}/x{n}"], capture_output=True, text=True, input=h.get("in", ""), timeout=20)
            if (q.stdout, q.returncode) != (p.stdout, p.returncode): return name, f"--stress-alloc={n}: exit {q.returncode}, {q.stdout[:300]!r}"
    return name, None
# A merge that was committed without being resolved.
for m in glob.glob(D + "/../*.md") + glob.glob(D + "/../[!l]*/**/*.md", recursive=True):
    if re.search(r"^(<{7}|>{7}) ", open(m).read(), re.M): sys.exit(f"{m}: unresolved merge conflict")
fs = sorted(glob.glob(D + "/run/*.opt") + glob.glob(D + "/fail/*.opt") + (glob.glob(D + "/wasm/*.opt") if WASM else []))
def safe(f):
    try: return one(f)
    except Exception as e: return os.path.relpath(f, D), f"{type(e).__name__}: {str(e)[:300]}"
with tempfile.TemporaryDirectory() as docs:
    # Programs in the documentation are tests too, so it cannot fall behind the compiler.
    for m in sorted(glob.glob(D + "/../docs/*.md")):
        for i, src in enumerate(re.findall(r"^```opt\n(.*?)^```", open(m).read(), re.M | re.S), 1):
            f = f"{docs}/{os.path.basename(m)}-{i}.opt"; open(f, "w").write(src); fs.append(f)
            if not src.startswith("//! "): sys.exit(f"{m}: program {i} must start with its expected result (//!)")
    with ThreadPoolExecutor(os.cpu_count()) as ex: res = list(ex.map(safe, fs))
bad = [r for r in res if r[1]]
for n, e in bad: print(f"FAIL {n}: {e}")
print(f"{len(res) - len(bad)}/{len(res)} tests pass"); sys.exit(bool(bad))
