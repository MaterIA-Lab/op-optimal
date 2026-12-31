#!/usr/bin/env python3
"""Runs every test in run/ (compile, execute, compare) and fail/ (must be rejected), in parallel."""
import glob, json, os, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor
D = os.path.dirname(os.path.abspath(__file__)); OPT = os.environ.get("OPTIMAL") or os.path.join(D, "../compiler/target/release/optimal")
def head(f): return dict(l[4:].rstrip("\n").split(": ", 1) for l in open(f) if l.startswith("//! "))
def one(f):
    h = head(f); name = os.path.relpath(f, D)
    with tempfile.TemporaryDirectory() as d:
        c = subprocess.run([OPT, "build", f, "-o", d + "/x", "--json"], capture_output=True, text=True, timeout=60)
        if "error" in h:  # rejected, and for the reason the test is about
            got = json.loads(c.stdout).get("errors", []) if c.returncode == 1 else []
            return name, None if any(e["code"] == h["error"] and h["says"] in e["message"] for e in got) else f"wanted {h['error']} {h['says']!r}, got {c.stdout[:300]}{c.stderr[:300]}"
        if c.returncode: return name, c.stdout[:500] + c.stderr[:500]
        if "hangs" in h:  # must still be running: neither finished nor killed by a fault
            try: return name, f"finished with {subprocess.run([d + '/x'], capture_output=True, timeout=1).returncode}"
            except subprocess.TimeoutExpired: return name, None
        p = subprocess.run([d + "/x"], capture_output=True, text=True, timeout=20)
        if p.returncode != int(h.get("exit", 0)): return name, f"exit {p.returncode}: {p.stderr}"
        if p.stdout.rstrip("\n") != h["out"]: return name, f"wanted {h['out']!r}, got {p.stdout!r}"
        if h.get("err", "") not in p.stderr: return name, f"stderr {p.stderr!r}"
    return name, None
fs = sorted(glob.glob(D + "/run/*.opt") + glob.glob(D + "/fail/*.opt"))
def safe(f):
    try: return one(f)
    except Exception as e: return os.path.relpath(f, D), f"{type(e).__name__}: {str(e)[:300]}"
with ThreadPoolExecutor(os.cpu_count()) as ex: res = list(ex.map(safe, fs))
bad = [r for r in res if r[1]]
for n, e in bad: print(f"FAIL {n}: {e}")
print(f"{len(res) - len(bad)}/{len(res)} tests pass"); sys.exit(bool(bad))
