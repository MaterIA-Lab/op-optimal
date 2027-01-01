#!/usr/bin/env python3
"""Short loops on rows of a long array of random numbers, so that no row repeats soon: ns per loop.
Usage, from the project root: short.py NAME=COMPILER ..."""
import os, subprocess, sys
CPU = str(max(os.sched_getaffinity(0))); who = dict(a.split("=", 1) for a in sys.argv[1:])
L = {"count_i32": ("i32", "if a[lo + i] < k { s = s +% 1; }"), "sum_other_u8": ("u8", "if a[lo + i] < k { s = s +% i64(b[lo + i]); }"), "store_i32": ("i32", "if a[lo + i] < k { d[lo + i] = b[lo + i]; }"), "clamp_i32": ("i32", "if a[lo + i] < k { d[lo + i] = a[lo + i]; } else { d[lo + i] = k; }")}
for k, (e, body) in L.items():
    for n in (2, 5, 7, 13, 20, 39):
        text = ""
        for pc in (0, 1, 10, 50):
            open("lab/h.opt", "w").write(f"""fn kernel(m: i64, lo: i64, n: i64, a: &[{e}; m], b: &[{e}; m], d: &mut [{e}; m], k: {e}) -> i64 requires 0 <= lo, 0 <= n, lo + n <= m {{ var s: i64 = 0; for i in 0..n {{ {body} }} return s; }}
fn main() -> i32 effects io, alloc {{
    region {{
        let m: i64 = 40000; let a = alloc [{e}; m]; let b = alloc [{e}; m]; let d = alloc [{e}; m]; let kk = alloc [{e}; 1]; kk[0] = {pc}; let nn = alloc [i64{{0..40}}; 1]; nn[0] = {n}; var x: u64 = 88172645463325252;
        for z in 0..m {{ x = x ^ (x << 13); x = x ^ (x >> 7); x = x ^ (x << 17); a[z] = {e}(x % 100); b[z] = {e}((x >> 32) % 100); }}
        var best: i64 = 9000000000000000000; var sum: i64 = 0;
        for r in 0..25 {{ let t = clock_ns(); for q in 0..1000 {{ sum = sum +% kernel(_, q * 39, nn[0], &a, &b, &mut d, kk[0]); }} best = min(best, clock_ns() -% t); }}
        for z in 0..m {{ sum = sum *% 31 +% i64(d[z]); }} print_i64(best); print(_, " "); print_i64(sum); newline();
    }}
    return 0;
}}
"""); r = []; sums = set()
            for c in who.values():
                subprocess.run([c, "build", "lab/h.opt", "-o", "lab/h"], check=True); o = [subprocess.run(["taskset", "-c", CPU, "lab/h"], capture_output=True, text=True).stdout.split() for _ in range(7)]
                r.append(min(int(x[0]) for x in o) / 1000); sums |= {x[1] for x in o}
            assert len(sums) == 1; text += f"   {pc:2}%:" + "".join(f" {x:6.1f}" for x in r)
        print(f"{k:13} n={n:2}{text}", flush=True)
