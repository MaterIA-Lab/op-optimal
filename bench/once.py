#!/usr/bin/env python3
"""Loops that run once, as WebAssembly in Node: how near are they to what the engine's good compiler gives?

An engine compiles each function quickly and badly first and cannot replace one that is running. Each program of
once/ does its work in one go, directly in `main` or in a function called once, and prints the nanoseconds it took
and a checksum. Every build runs in a fresh process, interleaved. `good` is the build `never` (loops stay where they
are) with only the good compiler of V8 (`node --no-liftoff`): the time without the problem.

Usage: once.py [results.json] [name=options ...]   ROUNDS (default 9), OPTIMAL, ONLY=program,program, DIR=kernels for the six kernels
  C=1 also times the programs of once.c, built by clang, with both compilers of the engine.
  Extra builds, for example: once.py out.json stepping=--hand-back=1024,1,1 whole=--hand-back=1024,99999999999,99999999999"""
import glob, json, os, random, re, statistics, subprocess, sys, tempfile
D = os.path.dirname(os.path.abspath(__file__)); OPT = os.environ.get("OPTIMAL") or os.path.join(D, "../compiler/target/release/optimal"); ROUNDS = int(os.environ.get("ROUNDS", 9))
DIR = os.environ.get("DIR", "once"); RUN = D + "/../web/run.mjs"
CLANG = ["clang", "--target=wasm32", "-O3", "-msimd128", "-mbulk-memory", "-msign-ext", "-mnontrapping-fptoint", "-ffp-contract=off", "-nostdlib", "-Wl,--no-entry"]
IN_C = set(re.findall(r'IS\("(\w+)"\)', open(D + "/once.c").read())) if os.environ.get("C") and DIR == "once" else set()
median, gmean = statistics.median, statistics.geometric_mean
out = next((a for a in sys.argv[1:] if "=" not in a), None)
builds = {"never": ["--hand-back=never"], "hand-back": [], **{a.split("=", 1)[0]: a.split("=", 1)[1].split() for a in sys.argv[1:] if "=" in a}}
def interval(a, b, draws=4000):
    """95% interval of median(a) / median(b), resampling rounds."""
    r = random.Random(1); x = []
    for _ in range(draws):
        ix = [r.randrange(len(a)) for _ in a]; x.append(median(a[i] for i in ix) / median(b[i] for i in ix))
    x.sort(); return [x[int(.025 * draws)], x[int(.975 * draws)]]
with tempfile.TemporaryDirectory() as T:
    for h in ("stdio", "stdlib", "string", "time", "math"): open(f"{T}/{h}.h", "w").write('#include "wasm_libc.h"\n')
    ks = [k for k in sorted(os.path.basename(f)[:-4] for f in glob.glob(f"{D}/{DIR}/*.opt")) if k in os.environ.get("ONLY", k).split(",")]
    cmd = {}; size = {}
    for k in ks:
        for b, x in builds.items():
            subprocess.run([OPT, "build", f"{D}/{DIR}/{k}.opt", "--target=wasm32", "-o", f"{T}/{k}.{b}.wasm", *x], check=True); size.setdefault(k, {})[b] = os.path.getsize(f"{T}/{k}.{b}.wasm")
        cmd[k] = {"good": ["node", "--no-liftoff", RUN, f"{T}/{k}.never.wasm"], **{b: ["node", RUN, f"{T}/{k}.{b}.wasm"] for b in builds}}
        if k in IN_C:
            subprocess.run([*CLANG, "-I", T, "-I", D, f'-DKERNEL="{k}"', "-include", "wasm_libc.h", D + "/once.c", "-o", f"{T}/{k}.c.wasm"], check=True)
            cmd[k] |= {"clang": ["node", RUN, f"{T}/{k}.c.wasm"], "clang good": ["node", "--no-liftoff", RUN, f"{T}/{k}.c.wasm"]}
    t = {k: {b: [] for b in cmd[k]} for k in ks}; sums = {k: set() for k in ks}
    for r in range(ROUNDS):
        for k in ks:
            bs = list(cmd[k])
            for b in bs[r % len(bs):] + bs[:r % len(bs)]:
                o = subprocess.run(cmd[k][b], capture_output=True, text=True, check=True, stdin=subprocess.DEVNULL).stdout.split(); t[k][b].append(int(o[0])); sums[k].add(o[1])
    for k in ks:
        if len(sums[k]) != 1: sys.exit(f"{k}: results differ: {sums[k]}")
    res = {}
    cols = ["good", *builds]
    print(f"{'ms; times the good code':24}" + "".join(f"{b:>26}" for b in cols))
    for k in ks:
        # Each language is compared with its own module under the good compiler.
        own = lambda b: t[k]["clang good" if b.startswith("clang") else "good"]
        res[k] = {b: {"ms": median(v) / 1e6, "over_good": median(v) / median(own(b)), "ci95": interval(v, own(b)), "bytes": size[k].get(b), "runs_ns": v} for b, v in t[k].items()}
        print(f"{k:24}" + "".join(f"{r['ms']:9.2f} {r['over_good']:5.2f} [{r['ci95'][0]:.2f},{r['ci95'][1]:.2f}]" for r in (res[k][b] for b in cols)) + (f"   clang {res[k]['clang']['ms']:.2f}, {res[k]['clang']['over_good']:.2f} times its good code" if "clang" in res[k] else ""))
    print(f"{'geometric mean':24}" + "".join(f"{gmean(res[k][b]['over_good'] for k in ks):15.2f}{'':11}" for b in cols))
    print(f"{'bytes, all together':24}{'':26}" + "".join(f"{sum(size[k][b] for k in ks):15}{'':11}" for b in builds))
    if out: json.dump({"rounds": ROUNDS, "node": subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip(), "builds": builds, "programs": res}, open(out, "w"), indent=1)
