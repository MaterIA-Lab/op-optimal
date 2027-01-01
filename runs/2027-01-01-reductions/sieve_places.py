#!/usr/bin/env python3
"""The sieve of two compilers with the code at 32 places each. The only difference between the two programs is
16 bytes of code that runs once, before the loops, so this asks whether `placement.py`, with four places, saw
more than luck. With --align the second program is moved by those 16 bytes, so that its loops are at the very
addresses of the first one's. Usage: sieve_places.py ROUNDS before=CHECKOUT after=CHECKOUT [--align]"""
import os, random, shutil, statistics as st, subprocess, sys, tempfile
rounds = int(sys.argv[1]); who = dict(a.split("=", 1) for a in sys.argv[2:4]); MOVE = {n: 16 * k if "--align" in sys.argv else 0 for k, n in enumerate(who)}; CPU = str(max(os.sched_getaffinity(0)))
ROOT = os.path.dirname(os.path.abspath(__file__)) + "/../.."; places = [16 * k for k in random.Random(1).sample(range(256), 32)]
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    for n, root in who.items():
        w = f"{d}/{n}"; shutil.copytree(f"{root}/compiler", f"{w}/compiler", ignore=shutil.ignore_patterns("target")); shutil.copytree(f"{root}/std", f"{w}/std"); p = f"{w}/compiler/src/x64.rs"; src = open(p).read(); pad = "a.gap(Fill::Align(16));"; assert src.count(pad) == 1
        # One build that takes the place from the environment.
        open(p, "w").write(src.replace(pad, 'a.gap(Fill::Align(64)); a.b(&vec![0xCC; std::env::var("PLACE").unwrap().parse().unwrap()]);')); run(["cargo", "build", "--release", "-q"], cwd=f"{w}/compiler")
        for s in places: run([f"{w}/compiler/target/release/optimal", "build", f"{ROOT}/bench/kernels/sieve.opt", "-o", f"{d}/{n}-{s}"], env={**os.environ, "PLACE": str(s + MOVE[n])})
    names = [f"{n}-{s}" for s in places for n in who]; t = {n: [] for n in names}
    for r in range(rounds):
        random.Random(r).shuffle(names)
        for n in names: t[n].append(int(run(["taskset", "-c", CPU, f"{d}/{n}"], capture_output=True, text=True).stdout.split()[0]) / 1e6)
m = {n: [st.median(t[f"{n}-{s}"]) for s in places] for n in who}; a, b = who
for n in who: print(f"{n:8} mean {st.mean(m[n]):.3f} ms, standard error {st.stdev(m[n]) / len(places) ** .5:.3f}, from {min(m[n]):.3f} to {max(m[n]):.3f}")
rnd = random.Random(2); boot = sorted(st.mean(rnd.choices(m[a], k=32)) / st.mean(rnd.choices(m[b], k=32)) for _ in range(5000))
print(f"{a}/{b} {st.mean(m[a]) / st.mean(m[b]):.3f} [{boot[125]:.3f}, {boot[4874]:.3f}]")
