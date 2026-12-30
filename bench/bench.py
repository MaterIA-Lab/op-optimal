#!/usr/bin/env python3
"""Times every kernel in Optimal, C and Rust, interleaved, on one pinned core. Same inputs, same checksum required.
Each process reports the best of its own repetitions; we report the median over ROUNDS processes, with the range,
a 95% bootstrap interval for the ratio to the fastest reference, and the peak resident memory of the process.

Usage: bench.py [results.json]. ROUNDS (default 7), CPU (default: the last one we may use), and
OPTIMAL_BASE=path to an older compiler to time it in the same run."""
import glob, json, os, random, statistics, subprocess, sys, tempfile
D = os.path.dirname(os.path.abspath(__file__)); OPT = os.path.join(D, "../compiler/target/release/optimal"); ROUNDS = int(os.environ.get("ROUNDS", 7))
BASE = os.environ.get("OPTIMAL_BASE"); CPU = os.environ.get("CPU", str(max(os.sched_getaffinity(0))))
V3 = "-march=x86-64-v3"; REFS = ["gcc", "clang", "rust"]
def sh(c): subprocess.run(c, check=True)
def gmean(v): return statistics.geometric_mean(v)
def interval(ks, t, lang, draws=4000):
    """95% interval of the geometric mean of (fastest reference / lang), resampling whole rounds.
    It covers the variation inside this run, not between runs or hosts."""
    r = random.Random(1); out = []
    for _ in range(draws):
        ix = [r.randrange(ROUNDS) for _ in range(ROUNDS)]
        out.append(gmean([min(statistics.median([t[k][l][i] for i in ix]) for l in REFS) / statistics.median([t[k][lang][i] for i in ix]) for k in ks]))
    out.sort(); return [out[int(.025 * draws)], out[int(.975 * draws)]]
with tempfile.TemporaryDirectory() as T:
    ks = sorted(os.path.basename(f)[:-4] for f in glob.glob(D + "/kernels/*.opt"))
    procs = [subprocess.Popen(c) for c in [
        ["gcc", "-O3", V3, "-ffp-contract=off", D + "/ref.c", "-o", T + "/gcc", "-lm"], ["clang", "-O3", V3, "-ffp-contract=off", D + "/ref.c", "-o", T + "/clang", "-lm"],
        ["gcc", "-O2", "-fno-tree-vectorize", "-fno-tree-slp-vectorize", V3, "-ffp-contract=off", D + "/ref.c", "-o", T + "/gcc-scalar", "-lm"],
        ["gcc", "-O2", "-static", D + "/peak.c", "-o", T + "/peak"],
        ["rustc", "-C", "opt-level=3", "-C", "target-cpu=x86-64-v3", "-C", "codegen-units=1", D + "/ref.rs", "-o", T + "/rust"]]]
    assert not any(p.wait() for p in procs)
    compilers = {"optimal": OPT, **({"optimal-base": BASE} if BASE else {})}
    for k in ks:
        for l, c in compilers.items(): sh([c, "build", f"{D}/kernels/{k}.opt", "-o", f"{T}/{l}-{k}"])
    langs = [*compilers, "gcc-scalar", *REFS]; n = len(langs); res = {}; times = {}
    for k in ks:
        t = times[k] = {l: [] for l in langs}; mem = {l: [] for l in langs}; sums = {}
        for r in range(ROUNDS):
            for l in langs[r % n:] + langs[:r % n]:
                cmd = [f"{T}/{l}-{k}"] if l in compilers else [f"{T}/{l}", k]
                out = subprocess.run(["taskset", "-c", CPU, f"{T}/peak", *cmd], capture_output=True, text=True, check=True).stdout.split()
                t[l].append(int(out[0])); mem[l].append(int(out[-1])); sums.setdefault(out[1], set()).add(l)
        if len(sums) != 1: sys.exit(f"{k}: results differ: {sums}")
        res[k] = {l: {"median_ns": statistics.median(v), "min_ns": min(v), "max_ns": max(v), "peak_kib": statistics.median(mem[l]), "runs_ns": v} for l, v in t.items()}
        for l in compilers: res[k][l]["ratio_ci95"] = interval([k], times, l)
        lo, hi = res[k]["optimal"]["ratio_ci95"]
        print(f"{k:8}" + "".join(f"  {l} {res[k][l]['median_ns'] / 1e6:.3f} ms" for l in langs) + f"   best/optimal {min(res[k][l]['median_ns'] for l in REFS) / res[k]['optimal']['median_ns']:.2f}x [{lo:.2f}, {hi:.2f}]")
        print("        peak KiB:" + "".join(f"  {l} {res[k][l]['peak_kib']:.0f}" for l in langs))
    total = {l: {"gmean": gmean([min(res[k][x]["median_ns"] for x in REFS) / res[k][l]["median_ns"] for k in ks]), "ci95": interval(ks, times, l)} for l in compilers}
    for l, g in total.items(): print(f"geometric mean, fastest reference / {l}: {g['gmean']:.3f}x [{g['ci95'][0]:.3f}, {g['ci95'][1]:.3f}]")
    if len(sys.argv) > 1: json.dump({"rounds": ROUNDS, "cpu": CPU, "kernels": res, "total": total}, open(sys.argv[1], "w"), indent=1)
