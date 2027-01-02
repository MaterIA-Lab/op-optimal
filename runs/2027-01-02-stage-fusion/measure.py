#!/usr/bin/env python3
"""Times with and without stage fusion, interleaved, on one core. From the project root: python3 runs/2027-01-02-stage-fusion/measure.py OUT.json"""
import glob, json, os, re, statistics as st, subprocess, sys, tempfile, time
H = os.path.dirname(os.path.abspath(__file__)); ROOT = f"{H}/../.."; OPT = f"{ROOT}/compiler/target/release/optimal"; ROUNDS = 15
def sh(*a): return subprocess.run(a, capture_output=True, text=True, check=True).stdout
def spread(v): v = sorted(v); return st.median(v), v[len(v) // 4], v[-1 - len(v) // 4]
out = {}
with tempfile.TemporaryDirectory() as d:
    sh("gcc", "-O2", f"{ROOT}/bench/peak.c", "-o", f"{d}/peak")
    def race(name, cmds, timed):
        """`timed`: the program prints its own time in ns; otherwise the whole process is timed."""
        T = {k: [] for k in cmds}; said = set()
        for r in range(ROUNDS):
            ks = list(cmds); ks = ks[r % len(ks):] + ks[:r % len(ks)]
            for k in ks:
                t = time.perf_counter(); o = sh("taskset", "-c", "1", *cmds[k]); t = time.perf_counter() - t
                if timed: a, *b = o.split(); t = int(a) / 1e9; o = " ".join(b)
                T[k].append(t * 1e3); said.add(o)
        assert len(said) == 1, (name, said)
        mem = {k: int(sh(f"{d}/peak", *c).split()[-1]) for k, c in cmds.items() if c[0] != "node"}
        out[name] = {"ms": T, "peak_kib": mem}; base = T["separate"]
        for k in cmds: m, a, b = spread([x / y for x, y in zip(base, T[k])]); print(f"{name:24} {k:18} {st.median(T[k]):8.3f} ms  {m:.2f}x [{a:.2f}, {b:.2f}]  {mem.get(k, '-')} KiB", flush=True)
    src = open(f"{H}/pipeline.opt").read(); hand = open(f"{H}/pipeline_by_hand.opt").read()
    for w, h, n in ((320, 240, 400), (1920, 1080, 20), (6000, 4000, 5)):
        def size(s): return s.replace("let w: i64 = 1920; let h: i64 = 1080;", f"let w: i64 = {w}; let h: i64 = {h};").replace("for r in 0..20", f"for r in 0..{n}")
        open(f"{d}/p.opt", "w").write(size(src)); open(f"{d}/q.opt", "w").write(size(hand)); cmds = {}
        for k, f, e in (("separate", "p", ["--no-fuse"]), ("joined", "p", []), ("by hand", "q", ["--no-fuse"])): x = f"{d}/{k[:3]}{w}"; sh(OPT, "build", f"{d}/{f}.opt", "-o", x, *e); cmds[k] = [x]
        if w == 1920:
            for cc in ("gcc", "clang"):
                for k, e in ((cc, []), (cc + " by hand", ["-DJOINED"])): x = f"{d}/{k.replace(' ', '')}"; sh(cc, "-O3", "-march=x86-64-v3", *e, f"{H}/pipeline.c", "-o", x); cmds[k] = [x]
        race(f"pipeline {w}x{h}", cmds, True)
        cmds = {}
        for k, e in (("separate", ["--no-fuse"]), ("joined", [])): x = f"{d}/w{k}{w}"; sh(OPT, "build", f"{d}/p.opt", "-o", x, "--target=wasm32", *e); cmds[k] = ["node", f"{ROOT}/web/run.mjs", x]
        race(f"wasm pipeline {w}x{h}", cmds, True)
    # Twelve programs by an agent that had only read the guide, with other sizes. The whole process is timed.
    means = {}
    for w, h in ((320, 240), (1920, 1080), (4000, 3000)):
        for i in range(1, 13):
            if i == 10 and w == 4000: continue
            s = open(f"{H}/programs/{i:02}.{'fixed' if i == 5 else 'first'}.opt").read()
            s = re.sub(r"const W: i64 = \d+;", f"const W: i64 = {w};", s); s = re.sub(r"const H: i64 = \d+;", f"const H: i64 = {h};", s); s = re.sub(r"const N: i64 = \d+;", "const N: i64 = W * H;", s); s = re.sub(r"const M: i64 = \d+;", f"const M: i64 = {96 if w == 320 else 400};", s)
            open(f"{d}/p.opt", "w").write(s); cmds = {}
            for k, e in (("separate", ["--no-fuse"]), ("joined", [])): x = f"{d}/{k}{i}"; sh(OPT, "build", f"{d}/p.opt", "-o", x, *e); cmds[k] = [x]
            race(f"{i:02} {w}x{h}", cmds, False); means.setdefault(w, []).append(out[f"{i:02} {w}x{h}"])
        g = [st.geometric_mean([m["ms"]["separate"][r] / m["ms"]["joined"][r] for m in means[w]]) for r in range(ROUNDS)]; q = st.geometric_mean([m["peak_kib"]["separate"] / m["peak_kib"]["joined"] for m in means[w]])
        print(f"{w}x{h}: {len(means[w])} programs, geometric mean {spread(g)[0]:.3f}x [{spread(g)[1]:.3f}, {spread(g)[2]:.3f}], peak memory / {q:.2f}", flush=True)
json.dump(out, open(sys.argv[1], "w"))
