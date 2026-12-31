#!/usr/bin/env python3
"""Short 8-bit loops, where wider vectors leave more over. Usage: short_loops.py OLD NEW
(paths of two compilers). Median of 9 interleaved processes, each reporting its best of 20."""
import os, statistics, subprocess, sys, tempfile
PROG = """
fn kernel(n: i64{1..100000}, a: &[u8; n], d: &mut [u8; n]) { for i in 0..n { d[i] = u8((i32(a[i]) * 3 + 2) >> 2); } }
fn main() -> i32 effects io, alloc {
    region {
        let knob = alloc [i64{1..100000}; 1] ; knob[0] = @N;
        let n = knob[0]; let a = alloc [u8; n]; let d = alloc [u8; n];
        for i in 0..n { a[i] = u8%(i *% 37); }
        var best: i64 = 9000000000000000000; var sum: i64 = 0;
        for r in 0..20 { let t = clock_ns(); for k in 0..@CALLS { kernel(n, &a, &mut d); sum = sum +% i64(d[0]) +% i64(d[n - 1]); } best = min(best, clock_ns() -% t); }
        print_i64(best); print(_, " "); print_i64(sum); newline();
    }
    return 0;
}
"""
with tempfile.TemporaryDirectory() as T:
    for n in (7, 12, 20, 31, 33, 47, 70, 1000):
        calls = 4000000 // (n + 20); t = {"old": [], "new": []}; sums = set()
        src = f"{T}/p.opt"; open(src, "w").write(PROG.replace("knob = alloc [i64{1..100000}; 1] ;", "knob = alloc [i64{0..100000}; 1];").replace("knob[0] = @N;", f"knob[0] = {n};").replace("let n = knob[0];", "let n = max(knob[0], 1);").replace("@CALLS", str(calls)))
        for name, opt in zip(("old", "new"), sys.argv[1:3]): subprocess.run([opt, "build", src, "-o", f"{T}/{name}"], check=True)
        for r in range(9):
            for name in (("old", "new") if r % 2 else ("new", "old")):
                out = subprocess.run(["taskset", "-c", str(max(os.sched_getaffinity(0))), f"{T}/{name}"], capture_output=True, text=True, check=True).stdout.split()
                t[name].append(int(out[0])); sums.add(out[1])
        assert len(sums) == 1, sums
        o, w = (statistics.median(t[x]) / calls for x in ("old", "new"))
        print(f"n={n:5}  old {o:7.1f} ns/call  new {w:7.1f} ns/call  old/new {o / w:.2f}x")
