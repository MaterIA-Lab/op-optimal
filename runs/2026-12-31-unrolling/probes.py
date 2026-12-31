#!/usr/bin/env python3
"""Small vector loops of several body sizes and lengths, with each compiler's code at four places in memory.
Usage: probes.py ROUNDS OUT.json old=CHECKOUT new=CHECKOUT. The lengths are read from memory, so no compiler sees them."""
import json, os, shutil, statistics as st, subprocess, sys, tempfile
rounds, out = int(sys.argv[1]), sys.argv[2]; who = dict(a.split("=", 1) for a in sys.argv[3:]); a_, b_ = who
CPU = str(max(os.sched_getaffinity(0))); SHIFT = (0, 16, 32, 48); LENGTHS = (5, 20, 37, 100, 1000, 30000, 2000000)
T = """fn kernel(n: i64, m: i64{0..100000001}, k: %s, a: &[%s; m], b: &[%s; m], c: &mut [%s; m]) requires n <= m {
    for i in 0..n { %s }
}
fn main() -> i32 effects io, alloc {
    region {
        let m: i64 = %d; let a = alloc [%s; m]; let b = alloc [%s; m]; let c = alloc [%s; m]; let len = alloc [i64{0..m + 1}; 1]; len[0] = m;
        for i in 0..m { a[i] = %s; b[i] = %s; }
        var best: i64 = 9000000000000000000; var sum: i64 = 0;
        for r in 0..15 { let t = clock_ns(); for q in 0..%d { let n = len[0]; kernel(n, _, %s, &a, &b, &mut c); } best = min(best, clock_ns() -%% t); for i in 0..m { sum = sum *%% 31 +%% %s; } }
        print_i64(best); print(_, " "); print_i64(sum); newline();
    }
    return 0;
}
"""
F = ("0.5", "f64(i % 7)", "f64(i % 11)", "i64%(bits(c[i]))"); I = ("3", "i32(i % 7)", "i32(i % 11)", "i64(c[i])"); U = ("3", "u8(i % 7)", "u8(i % 11)", "i64(c[i])")
KINDS = {  # name: (instructions of the vector body, element, loop body, ...)
    "copy": (2, "i32", "c[i] = a[i];", *I), "bytes": (4, "u8", "c[i] = u8%(a[i] +% b[i]);", *U), "triad": (5, "f64", "c[i] = a[i] + k * b[i];", *F),
    "chain8": (8, "f64", "c[i] = (a[i] + k * b[i]) * k + b[i];", *F), "mix": (10, "i32", "c[i] = max(min((a[i] ^ k) +% b[i] *% 5, 1000), a[i] & b[i]);", *I),
    "chain11": (11, "f64", "c[i] = (((a[i] + k * b[i]) * k + b[i]) * a[i] - k) * k;", *F)}
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    for n, root in who.items():
        w = f"{d}/{n}"; shutil.copytree(f"{root}/compiler", f"{w}/compiler", ignore=shutil.ignore_patterns("target")); shutil.copytree(f"{root}/std", f"{w}/std"); p = f"{w}/compiler/src/x64.rs"; src = open(p).read(); pad = "a.gap(Fill::Align(16));"; assert src.count(pad) == 1
        for s in SHIFT: open(p, "w").write(src.replace(pad, f"a.gap(Fill::Align(64)); a.b(&[0xCC; {s}]);")); run(["cargo", "build", "--release", "-q"], cwd=f"{w}/compiler"); shutil.copy(f"{w}/compiler/target/release/optimal", f"{d}/cc-{n}{s}")
    res = {}
    for k, (size, t, body, kk, a, b, c) in KINDS.items():
        for m in LENGTHS:
            f = f"{d}/p.opt"; reps = max(2, 1000000 // (m + 20)); open(f, "w").write(T % (t, t, t, t, body, m, t, t, t, a, b, reps, kk, c))
            names = [f"{n}{s}" for s in SHIFT for n in who]; ts = {n: [] for n in names}; sums = set()
            for n in names: run([f"{d}/cc-{n}", "build", f, "-o", f"{d}/{n}"])
            for r in range(rounds):
                for n in names[r % len(names):] + names[:r % len(names)]: x = run(["taskset", "-c", CPU, f"{d}/{n}"], capture_output=True, text=True).stdout.split(); ts[n].append(int(x[0]) / reps); sums.add(x[1])
            assert len(sums) == 1, (k, m)
            q = {n: [st.median(ts[f"{n}{s}"]) for s in SHIFT] for n in who}; ratio = st.mean(q[a_]) / st.mean(q[b_])
            res[f"{k}/{m}"] = {"body": size, "ns_per_call": q, "ratio": ratio}
            print(f"{k:8} {size:2} instructions, length {m:7}: {st.mean(q[a_]):11.1f} -> {st.mean(q[b_]):11.1f} ns per call, {ratio:.3f}x", flush=True)
json.dump({"rounds": rounds, "results": res}, open(out, "w"), indent=1)
