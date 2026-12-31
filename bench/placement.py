#!/usr/bin/env python3
"""Compares compilers with the code of each program at four places in memory, and with C and Rust.

One binary per compiler measures the luck of its placement as much as the compiler: moving the same
code changes the sieve by up to 8%. Everything is interleaved on one pinned core.
Usage: placement.py ROUNDS OUT.json name=CHECKOUT [name=CHECKOUT ...]; the first is the baseline."""
import json, os, random, shutil, statistics as st, subprocess, sys, tempfile
D = os.path.dirname(os.path.abspath(__file__)); rounds, out = int(sys.argv[1]), sys.argv[2]
who = dict(a.split("=", 1) for a in sys.argv[3:]); first = next(iter(who))
CPU = os.environ.get("CPU", str(max(os.sched_getaffinity(0)))); K = "blur chase matmul sha256 sieve spmv".split(); SHIFT = (0, 16, 32, 48); REFS = ("gcc", "clang", "rust")
# How each version of x64.rs pads before a function, and the same with every function `S` bytes after a multiple of 64.
PADS = [("a.gap(Fill::Align(16, false));", "a.gap(Fill::Align(64, false)); a.b(&[0xCC; S]);"),
        ("a.gap(Fill::Align(16));", "a.gap(Fill::Align(64)); a.b(&[0xCC; S]);"),
        ("while a.code.len() % 16 != 0 { a.b(&[0xCC]); }", "while a.code.len() % 64 != S { a.b(&[0xCC]); }")]
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    for name, root in who.items():
        w = f"{d}/{name}"; shutil.copytree(f"{root}/compiler", f"{w}/compiler", ignore=shutil.ignore_patterns("target")); shutil.copytree(f"{root}/std", f"{w}/std")
        src = open(f"{w}/compiler/src/x64.rs").read(); (old, new), = [x for x in PADS if src.count(x[0]) == 1]
        for s in SHIFT:
            open(f"{w}/compiler/src/x64.rs", "w").write(src.replace(old, new.replace("S", str(s))))
            run(["cargo", "build", "--release", "-q"], cwd=f"{w}/compiler")
            for k in K: run([f"{w}/compiler/target/release/optimal", "build", f"{D}/kernels/{k}.opt", "-o", f"{d}/{name}{s}-{k}"])
    v3 = "-march=x86-64-v3"
    for cc in ("gcc", "clang"): run([cc, "-O3", v3, "-ffp-contract=off", f"{D}/ref.c", "-o", f"{d}/{cc}", "-lm"])
    run(["rustc", "-C", "opt-level=3", "-C", "target-cpu=x86-64-v3", "-C", "codegen-units=1", f"{D}/ref.rs", "-o", f"{d}/rust"])
    names = [f"{n}{s}" for s in SHIFT for n in who] + list(REFS); res = {}
    for k in K:
        t = {n: [] for n in names}; sums = set()
        for r in range(rounds):
            for n in names[r % len(names):] + names[:r % len(names)]:
                a = run(["taskset", "-c", CPU, *([f"{d}/{n}", k] if n in REFS else [f"{d}/{n}-{k}"])], capture_output=True, text=True).stdout.split(); t[n].append(int(a[0])); sums.add(a[1])
        assert len(sums) == 1, (k, sums); res[k] = t
def ratios(ix):
    """(baseline / compiler, fastest reference / compiler); a compiler's time is the mean over the
    four placements of the median over rounds."""
    q = {}
    for k, t in res.items():
        m = {n: st.median([v[i] for i in ix]) for n, v in t.items()}; c = {n: st.mean(m[f"{n}{s}"] for s in SHIFT) for n in who}
        for n in who: q[k, n] = (c[first] / c[n], min(m[r] for r in REFS) / c[n])
    for n in who: q["mean", n] = tuple(st.geometric_mean([q[k, n][j] for k in K]) for j in (0, 1))
    return q
rnd = random.Random(1); mid = ratios(range(rounds)); boot = [ratios([rnd.randrange(rounds) for _ in range(rounds)]) for _ in range(1000)]
ci = lambda key, j: [round(sorted(b[key][j] for b in boot)[i], 3) for i in (25, 974)]
summary = {}
for k in [*K, "mean"]:
    print(k, "" if k == "mean" else "  ".join(f"{r} {st.median(res[k][r]) / 1e6:.3f}" for r in REFS))
    for n in who:
        x = (k, n); summary[f"{k}/{n}"] = {"baseline_over": mid[x][0], "baseline_ci95": ci(x, 0), "reference_over": mid[x][1], "reference_ci95": ci(x, 1)}
        print(f"   {n:8} {first}/{n} {mid[x][0]:.3f} {ci(x, 0)}   fastest reference/{n} {mid[x][1]:.3f} {ci(x, 1)}  " + ("" if k == "mean" else " ".join(f"{st.median(res[k][f'{n}{s}']) / 1e6:.3f}" for s in SHIFT)))
json.dump({"rounds": rounds, "cpu": CPU, "ratios": summary, "runs_ns": res}, open(out, "w"), indent=1)
