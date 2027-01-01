#!/usr/bin/env python3
"""Time to check and to build every kernel and test program: new / old, best of 15. Usage: times.py OLD NEW"""
import glob, math, subprocess, sys, time
def best(c): return min((lambda s: (subprocess.run(c, capture_output=True), time.perf_counter() - s)[1])(time.perf_counter()) for _ in range(15))
for what in (["check"], ["build", "-o", "lab/t"]):
    r = {}
    for f in sorted(glob.glob("bench/kernels/*.opt") + glob.glob("tests/run/*.opt")):
        if subprocess.run([sys.argv[1], *what, f], capture_output=True).returncode: continue
        a, b = (best([c, *what, f]) for c in sys.argv[1:3]); r[f] = b / a, a * 1000, b * 1000
    print(what[0], "geomean", round(math.exp(sum(math.log(x[0]) for x in r.values()) / len(r)), 3), "of", len(r))
    for f, x in sorted(r.items(), key=lambda x: -x[1][0])[:5]: print(f"  {x[0]:.2f}  {x[1]:.2f} ms  {x[2]:.2f} ms  {f}")
