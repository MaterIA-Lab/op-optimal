#!/usr/bin/env python3
"""Times every kernel as WebAssembly in Node: Optimal against clang -O3 -msimd128, interleaved, with the same inputs and
the same checksum. Also the native Optimal program, to see what the browser costs. V8 compiles in a second thread, so
nothing is pinned to a core: keep the machine idle. Each process reports the best of its own repetitions. C is built with 64-bit and with
32-bit indices, and the faster of the two is the reference.

Usage: wasm.py [results.json]. ROUNDS (default 7)."""
import glob, json, os, random, statistics, subprocess, sys, tempfile
D = os.path.dirname(os.path.abspath(__file__)); OPT = os.path.join(D, "../compiler/target/release/optimal"); ROUNDS = int(os.environ.get("ROUNDS", 7))
NODE = ["node", D + "/../web/run.mjs"]
CLANG = ["clang", "--target=wasm32", "-O3", "-msimd128", "-mbulk-memory", "-msign-ext", "-mnontrapping-fptoint", "-ffp-contract=off", "-nostdlib", "-Wl,--no-entry"]
# Sizes and indices of 64 bits, as in the native reference, and of 32, as the addresses of wasm32. The faster one counts.
C = {"clang": [], "clang-i32": ["-DI=int32_t"]}
gmean, median = statistics.geometric_mean, statistics.median
def best(t, l, ix): return min(median([t[x][i] for i in ix]) for x in (C if l == "clang" else [l]))
def interval(ks, t, a, b, draws=4000):
    """95% interval of the geometric mean of time(a) / time(b), resampling whole rounds."""
    r = random.Random(1); out = []
    for _ in range(draws):
        ix = [r.randrange(ROUNDS) for _ in range(ROUNDS)]; out.append(gmean([best(t[k], a, ix) / best(t[k], b, ix) for k in ks]))
    out.sort(); return [out[int(.025 * draws)], out[int(.975 * draws)]]
with tempfile.TemporaryDirectory() as T:
    for h in ("stdio", "stdlib", "string", "time", "math"): open(f"{T}/{h}.h", "w").write('#include "wasm_libc.h"\n')
    ks = sorted(os.path.basename(f)[:-4] for f in glob.glob(D + "/kernels/*.opt")); cmd = {}; size = {}
    for k in ks:
        for l, x in C.items(): subprocess.run([*CLANG, *x, "-I", T, "-I", D, f'-DKERNEL="{k}"', D + "/ref.c", "-include", "wasm_libc.h", "-o", f"{T}/{k}.{l}.wasm"], check=True)
        subprocess.run([OPT, "build", f"{D}/kernels/{k}.opt", "--target=wasm32", "-o", f"{T}/{k}.wasm"], check=True)
        subprocess.run([OPT, "build", f"{D}/kernels/{k}.opt", "-o", f"{T}/{k}"], check=True)
        cmd[k] = {"optimal": [*NODE, f"{T}/{k}.wasm"], **{l: [*NODE, f"{T}/{k}.{l}.wasm"] for l in C}, "native": [f"{T}/{k}"]}
    t = {k: {l: [] for l in cmd[k]} for k in ks}; sums = {k: set() for k in ks}
    for r in range(ROUNDS):
        for k in ks:
            ls = list(cmd[k])
            for l in ls[r % 4:] + ls[:r % 4]:
                o = subprocess.run(cmd[k][l], capture_output=True, text=True, check=True, stdin=subprocess.DEVNULL).stdout.split(); t[k][l].append(int(o[0])); sums[k].add(o[1])
    for k in ks:
        if len(sums[k]) != 1: sys.exit(f"{k}: results differ: {sums[k]}")
    res = {}
    for name, sel in [*((k, [k]) for k in ks), ("geometric mean", ks)]:
        ci, cost = interval(sel, t, "clang", "optimal"), interval(sel, t, "optimal", "native")
        x, y = (gmean([best(t[k], a, range(ROUNDS)) / best(t[k], b, range(ROUNDS)) for k in sel]) for a, b in (("clang", "optimal"), ("optimal", "native")))
        res[name] = {"clang/optimal": x, "ci95": ci, "optimal/native": y, "native_ci95": cost, **({"runs_ns": t[name]} if name in t else {})}
        print(f"{name:15}" + ("".join(f" {l} {median(v) / 1e6:.3f} ms " for l, v in t[name].items()) if name in t else "") + f"  clang/optimal {x:.2f}x [{ci[0]:.2f}, {ci[1]:.2f}]   time against native {y:.2f}x [{cost[0]:.2f}, {cost[1]:.2f}]")
    if len(sys.argv) > 1: json.dump({"rounds": ROUNDS, "node": subprocess.run(["node", "--version"], capture_output=True, text=True).stdout.strip(), "kernels": res}, open(sys.argv[1], "w"), indent=1)
