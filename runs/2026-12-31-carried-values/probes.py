#!/usr/bin/env python3
"""Loops that read again what an earlier turn loaded or stored, with each compiler's code at four places in memory.
Usage: probes.py ROUNDS OUT.json old=CHECKOUT new=CHECKOUT. The lengths are read from memory, so no compiler sees them."""
import json, os, shutil, statistics as st, subprocess, sys, tempfile
rounds, out = int(sys.argv[1]), sys.argv[2]; who = dict(a.split("=", 1) for a in sys.argv[3:]); a_, b_ = who
CPU = str(max(os.sched_getaffinity(0))); SHIFT = (0, 16, 32, 48); LENGTHS = (3, 16, 100, 1000, 100000)
KERNEL = "fn kernel(n: i64, m: i64{1..100000001}, a: &[%s; m + 8], c: &mut [%s; m + 8]) -> i64 requires n <= m {\n    %s\n}\n"
MAIN = """fn main() -> i32 effects io, alloc {
    region {
        let m: i64 = %d; let a = alloc [%s; m + 8]; let c = alloc [%s; m + 8]; let len = alloc [i64{0..m + 1}; 1]; len[0] = m;
        for i in 0..m + 8 { a[i] = %s; }
        var best: i64 = 9000000000000000000; var sum: i64 = 0;
        for r in 0..15 { let t = clock_ns(); for q in 0..%d { let n = len[0]; sum = sum *%% 31 +%% kernel(n, m, &a, &mut c); } best = min(best, clock_ns() -%% t); for i in 0..m { sum = sum *%% 31 +%% %s; } }
        print_i64(best); print(_, " "); print_i64(sum); newline();
    }
    return 0;
}
"""
I = ("i32", "i32(i * 7919 % 1000)", "i64(c[i])"); F = ("f64", "f64(i * 7919 % 11) * 0.125", "i64%(bits(c[i]))")
KINDS = {  # name: (what is handed over, (element, ...), body)
    "filter": ("a store, one turn", F, "for i in 0..n { c[i + 1] = c[i] * 0.5 + a[i]; } return 0;"),
    "sums": ("a store, one turn", I, "for i in 0..n { c[i + 1] = c[i] +% a[i]; } return 0;"),
    "pairs": ("a store, two turns", I, "for i in 0..n { c[i + 2] = (c[i] +% c[i + 1]) ^ a[i]; } return 0;"),
    "smooth": ("a store, one turn", I, "for i in 0..n { c[i + 1] = (c[i] +% c[i + 2] +% a[i]) >> 1; } return 0;"),
    "steps": ("a load, one turn", I, "var s: i64 = 0; for i in 0..n { let d = i64(a[i + 1]) - i64(a[i]); s = s +% d *% d; } return s;"),
    "rows": ("a load, one turn", I, "var s: i64 = 0; for i in 0..n { let p = i64(a[i]); let q = i64(a[i + 1]); if p < q { s = s +% p; } else { s = s ^ q; } } return s;"),
    "five": ("loads, four turns", F, "var s: f64 = 0.0; for i in 0..n { s = s * 0.5 + (a[i] + a[i + 4]) + (a[i + 1] + a[i + 3]) + a[i + 2]; } return i64%(bits(s));")}
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    for n, root in who.items():
        w = f"{d}/{n}"; shutil.copytree(f"{root}/compiler", f"{w}/compiler", ignore=shutil.ignore_patterns("target")); shutil.copytree(f"{root}/std", f"{w}/std"); p = f"{w}/compiler/src/x64.rs"; src = open(p).read(); pad = "a.gap(Fill::Align(16));"; assert src.count(pad) == 1
        for s in SHIFT: open(p, "w").write(src.replace(pad, f"a.gap(Fill::Align(64)); a.b(&[0xCC; {s}]);")); run(["cargo", "build", "--release", "-q"], cwd=f"{w}/compiler"); shutil.copy(f"{w}/compiler/target/release/optimal", f"{d}/cc-{n}{s}")
    res = {}
    for k, (what, (t, a, c), body) in KINDS.items():
        for m in LENGTHS:
            f = f"{d}/p.opt"; reps = max(2, 1000000 // (m + 20)); open(f, "w").write(KERNEL % (t, t, body) + MAIN % (m, t, t, a, reps, c))
            names = [f"{n}{s}" for s in SHIFT for n in who]; ts = {n: [] for n in names}; sums = set()
            for n in names: run([f"{d}/cc-{n}", "build", f, "-o", f"{d}/{n}"])
            for r in range(rounds):
                for n in names[r % len(names):] + names[:r % len(names)]: x = run(["taskset", "-c", CPU, f"{d}/{n}"], capture_output=True, text=True).stdout.split(); ts[n].append(int(x[0]) / reps); sums.add(x[1])
            assert len(sums) == 1, (k, m)
            q = {n: [st.median(ts[f"{n}{s}"]) for s in SHIFT] for n in who}; ratio = st.mean(q[a_]) / st.mean(q[b_])
            res[f"{k}/{m}"] = {"carried": what, "ns_per_call": q, "ratio": ratio}
            print(f"{k:8} {what:18}, length {m:7}: {st.mean(q[a_]):11.1f} -> {st.mean(q[b_]):11.1f} ns per call, {ratio:.3f}x", flush=True)
json.dump({"rounds": rounds, "results": res}, open(out, "w"), indent=1)
