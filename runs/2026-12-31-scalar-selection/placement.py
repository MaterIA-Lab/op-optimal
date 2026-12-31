#!/usr/bin/env python3
"""Old and new compiler with the code of the program at four places each, against the C and Rust
references, interleaved on one core. One binary per compiler measures placement luck as much as the
compiler: sieve moves by 8%. Usage: placement.py OLD_CHECKOUT NEW_CHECKOUT ROUNDS OUT.json"""
import json, os, random, shutil, statistics as st, subprocess, sys, tempfile
old, new, rounds, out = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
CPU = str(max(os.sched_getaffinity(0))); K = "blur chase matmul sha256 sieve spmv".split(); SHIFT = (0, 16, 32, 48); REFS = ("gcc", "clang", "rust")
FIND = "    while a.code.len() % 16 != 0 { a.b(&[0xCC]); }\n    a.bind(fl[me]);"
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    for name, root in (("old", old), ("new", new)):
        w = f"{d}/{name}"; shutil.copytree(f"{root}/compiler", f"{w}/compiler", ignore=shutil.ignore_patterns("target")); shutil.copytree(f"{root}/std", f"{w}/std")
        src = open(f"{w}/compiler/src/x64.rs").read(); assert src.count(FIND) == 1
        for s in SHIFT:
            open(f"{w}/compiler/src/x64.rs", "w").write(src.replace(FIND, FIND.replace("% 16 != 0", f"% 64 != {s}")))
            run(["cargo", "build", "--release", "-q"], cwd=f"{w}/compiler")
            for k in K: run([f"{w}/compiler/target/release/optimal", "build", f"{new}/bench/kernels/{k}.opt", "-o", f"{d}/{name}{s}-{k}"])
    v3 = "-march=x86-64-v3"; C = f"{new}/bench/ref.c"
    for cc in ("gcc", "clang"): run([cc, "-O3", v3, "-ffp-contract=off", C, "-o", f"{d}/{cc}", "-lm"])
    run(["rustc", "-C", "opt-level=3", "-C", "target-cpu=x86-64-v3", "-C", "codegen-units=1", f"{new}/bench/ref.rs", "-o", f"{d}/rust"])
    names = [f"{n}{s}" for s in SHIFT for n in ("old", "new")] + list(REFS); res = {}
    for k in K:
        t = {n: [] for n in names}; sums = set()
        for r in range(rounds):
            for n in names[r % len(names):] + names[:r % len(names)]:
                a = run(["taskset", "-c", CPU, *([f"{d}/{n}", k] if n in REFS else [f"{d}/{n}-{k}"])], capture_output=True, text=True).stdout.split(); t[n].append(int(a[0])); sums.add(a[1])
        assert len(sums) == 1, (k, sums); res[k] = t
def stats(ix):
    """Per kernel: the mean over placements of the median time, and the fastest reference."""
    m = {k: {n: st.median([v[i] for i in ix]) for n, v in t.items()} for k, t in res.items()}
    q = {k: (st.mean(x[f"old{s}"] for s in SHIFT), st.mean(x[f"new{s}"] for s in SHIFT), min(x[r] for r in REFS)) for k, x in m.items()}
    f = {k: (o / n, b / n) for k, (o, n, b) in q.items()}; f["mean"] = tuple(st.geometric_mean([f[k][j] for k in K]) for j in (0, 1)); return f
rnd = random.Random(1); mid = stats(range(rounds)); boot = [stats([rnd.randrange(rounds) for _ in range(rounds)]) for _ in range(1000)]
ci = lambda k, j: [round(sorted(b[k][j] for b in boot)[i], 3) for i in (25, 974)]
for k in [*K, "mean"]:
    ms = "" if k == "mean" else "  old " + " ".join(f"{st.median(res[k][f'old{s}']) / 1e6:.3f}" for s in SHIFT) + " | new " + " ".join(f"{st.median(res[k][f'new{s}']) / 1e6:.3f}" for s in SHIFT) + " | " + " ".join(f"{r} {st.median(res[k][r]) / 1e6:.3f}" for r in REFS)
    print(f"{k:7} old/new {mid[k][0]:.3f} {ci(k, 0)}  fastest reference/new {mid[k][1]:.3f} {ci(k, 1)}{ms}")
json.dump({"rounds": rounds, "cpu": CPU, "runs_ns": res, "ratios": {k: {"old_over_new": mid[k][0], "ci95_old": ci(k, 0), "reference_over_new": mid[k][1], "ci95_reference": ci(k, 1)} for k in mid}}, open(out, "w"), indent=1)
