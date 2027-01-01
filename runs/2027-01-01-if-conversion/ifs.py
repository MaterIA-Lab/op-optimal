#!/usr/bin/env python3
"""Loops with an `if` inside, for several probabilities that it is taken: Optimal before and after, against
gcc, clang and Rust on the same loop. Every program must compute the same value.
Usage: ifs.py ROUNDS OUT.json old=COMPILER new=COMPILER [--no-refs] [--only=NAME,...] [--n=1000] [--percent=0,1,10,50,100]
`a` holds numbers from 0 to 99 in an order that a branch predictor cannot learn from one turn to the next;
`a[i] < k` is true for about k in a hundred. `k` is read from memory, so no compiler sees it."""
import json, os, statistics as st, subprocess, sys, tempfile
args = [a for a in sys.argv[1:] if not a.startswith("--")]; opts = dict((a[2:].split("=", 1) + [""])[:2] for a in sys.argv[1:] if a.startswith("--"))
rounds, out = int(args[0]), args[1]; who = dict(a.split("=", 1) for a in args[2:]); first, *_, new = who
CPU = os.environ.get("CPU", str(max(os.sched_getaffinity(0)))); N = int(opts.get("n", 1000)); PC = [int(x) for x in opts.get("percent", "0,1,10,50,100").split(",")]
# name: element of a, of b and d, type of the result ("" if the loop writes d), start, body in Optimal, in C, in Rust (None: as C)
L = {
    "count_i32": ("i32", "i32", "i64", "0", "if a[i] < k { s = s +% 1; }", "if (a[i] < k) s += 1;"),
    "count_u8": ("u8", "u8", "i64", "0", "if a[i] < k { s = s +% 1; }", "if (a[i] < k) s += 1;"),
    "sum_i32": ("i32", "i32", "i64", "0", "if a[i] < k { s = s +% i64(a[i]); }", "if (a[i] < k) s += a[i];"),
    "sum_other": ("i32", "i32", "i64", "0", "if a[i] >= k { continue; } s = s +% i64(b[i]);", "if (a[i] >= k) continue; s += b[i];"),
    "sum_other_u8": ("u8", "u8", "i64", "0", "if a[i] < k { s = s +% i64(b[i]); }", "if (a[i] < k) s += b[i];"),
    "sum_f64": ("f64", "f64", "f64", "0.0", "if a[i] < k { s = s +~ b[i]; }", "if (a[i] < k) s += b[i];"),
    "and_i32": ("i32", "i32", "i64", "0", "if a[i] < k && b[i] > 20 { s = s +% 1; }", "if (a[i] < k && b[i] > 20) s += 1;"),
    "or_u8": ("u8", "u8", "i64", "0", "if a[i] < k || b[i] == 13 || b[i] == 10 { s = s +% 1; }", "if (a[i] < k || b[i] == 13 || b[i] == 10) s += 1;"),
    "max_i32": ("i32", "i32", "i32", "-9", "if a[i] < k { s = max(s, b[i]); }", "if (a[i] < k) s = s > b[i] ? s : b[i];"),
    "clamp_i32": ("i32", "i32", "", "", "if a[i] < k { d[i] = a[i]; } else { d[i] = k; }", "if (a[i] < k) d[i] = a[i]; else d[i] = k;"),
    "threshold_u8": ("u8", "u8", "", "", "if a[i] < k { d[i] = 255; } else { d[i] = 0; }", "if (a[i] < k) d[i] = 255; else d[i] = 0;"),
    "store_i32": ("i32", "i32", "", "", "if a[i] < k { d[i] = b[i]; }", "if (a[i] < k) d[i] = b[i];"),
    "store_u8": ("u8", "u8", "", "", "if a[i] < k { d[i] = b[i]; }", "if (a[i] < k) d[i] = b[i];"),
    "relu_f32": ("f32", "f32", "", "", "if a[i] < k { d[i] = b[i]; } else { d[i] = 0.0; }", "if (a[i] < k) d[i] = b[i]; else d[i] = 0.0f;"),
    "two_ifs": ("i32", "i32", "i64", "0", "if a[i] < k { s = s +% i64(b[i]); } if b[i] < 50 { s = s -% 1; }", "if (a[i] < k) s += b[i]; if (b[i] < 50) s -= 1;"),
    "heavy_i32": ("i32", "i32", "", "", "if a[i] < k { let x = b[i]; let y = (x *% 31 +% 7) ^ (x >> 3); let z = (y *% 17 +% x) ^ (y >> 5); let w = (z *% 13 +% y) ^ (z >> 7); let v = (w *% 11 +% z) ^ (w >> 2); d[i] = (v *% 7 +% w) ^ (v >> 9); }",
                  "if (a[i] < k) { int32_t x = b[i]; int32_t y = (x * 31u + 7u) ^ (x >> 3); int32_t z = (y * 17u + x) ^ (y >> 5); int32_t w = (z * 13u + y) ^ (z >> 7); int32_t v = (w * 11u + z) ^ (w >> 2); d[i] = (v * 7u + w) ^ (v >> 9); }",
                  "if *a < k { let x = *b; let y = (x.wrapping_mul(31).wrapping_add(7)) ^ (x >> 3); let z = (y.wrapping_mul(17).wrapping_add(x)) ^ (y >> 5); let w = (z.wrapping_mul(13).wrapping_add(y)) ^ (z >> 7); let v = (w.wrapping_mul(11).wrapping_add(z)) ^ (w >> 2); *d = (v.wrapping_mul(7).wrapping_add(w)) ^ (v >> 9); }"),
    "heavy_f64": ("f64", "f64", "", "", "if a[i] < k { let x = sqrt(b[i] + 1.0); let y = sqrt(x / (b[i] + 2.0)); d[i] = sqrt(y / (x + 3.0)); }", "if (a[i] < k) { double x = sqrt(b[i] + 1.0); double y = sqrt(x / (b[i] + 2.0)); d[i] = sqrt(y / (x + 3.0)); }",
                  "if *a < k { let x = (*b + 1.0).sqrt(); let y = (x / (*b + 2.0)).sqrt(); *d = (y / (x + 3.0)).sqrt(); }"),
    "steps_u8": ("u8", "u8", "", "", "if a[i] < k { let x = b[i]; let y = (x +% 3) ^ 5; let z = (y +% x) ^ 9; let w = (z +% y) ^ 17; let v = (w +% z) ^ 33; d[i] = (v +% w) ^ (y +% 1); }",
                 "if (a[i] < k) { uint8_t x = b[i], y = (uint8_t)(x + 3) ^ 5, z = (uint8_t)(y + x) ^ 9, w = (uint8_t)(z + y) ^ 17, v = (uint8_t)(w + z) ^ 33; d[i] = (uint8_t)(v + w) ^ (uint8_t)(y + 1); }",
                 "if *a < k { let x = *b; let y = x.wrapping_add(3) ^ 5; let z = y.wrapping_add(x) ^ 9; let w = z.wrapping_add(y) ^ 17; let v = w.wrapping_add(z) ^ 33; *d = v.wrapping_add(w) ^ y.wrapping_add(1); }"),
    "argmax": ("i32", "i32", "i64", "0", "if a[i] < k && b[i] > m { m = b[i]; s = i; }", "if (a[i] < k && b[i] > m) { m = b[i]; s = i; }"),
}
CT = {"u8": "uint8_t", "i16": "int16_t", "i32": "int32_t", "i64": "int64_t", "f64": "double", "f32": "float"}
REPS = max(4, 300000 // (N + 20)); FUNC = opts.get("places", "0")
def opt(k, pc):
    e, e2, r, s0, body, *_ = L[k]; fl = e[0] == "f"; m = "var m: i32 = -1; " if k == "argmax" else ""
    s0 = f"-{r}({s0[1:]})" if s0[:1] == "-" else f"{r}({s0})"
    var, ret, res = (f"var s: {r} = {s0}; ", "return s;", f" -> {r}") if r else ("", "", "")
    call = f"let v = kernel(n, &a, &b, &mut d, kk[0]); sum = (sum ^ {'i64%(bits(v))' if r == 'f64' else 'i64%(v)'}) +% 1;" if r else "kernel(n, &a, &b, &mut d, kk[0]);"
    seen = {"f64": "i64%(bits(d[z]))", "f32": "i64%(bits(f64(d[z])))"}.get(e2, "i64%(d[z])")
    return f"""fn kernel(n: i64, a: &[{e}; n], b: &[{e2}; n], d: &mut [{e2}; n], k: {e}){res} {{ {var}{m}for i in 0..n {{ {body} }} {ret} }}
fn main() -> i32 effects io, alloc {{
    region {{
        let n: i64 = {N}; let a = alloc [{e}; n]; let b = alloc [{e2}; n]; let d = alloc [{e2}; n]; let kk = alloc [{e}; 1]; kk[0] = {pc}{'.0' if fl else ''};
        var x: u64 = 88172645463325252;
        for z in 0..n {{ x = x ^ (x << 13); x = x ^ (x >> 7); x = x ^ (x << 17); a[z] = {e}({'i32(x % 100)' if fl else 'x % 100'}); b[z] = {e2}({'i32((x >> 32) % 100)' if fl else '(x >> 32) % 100'}); }}
        var best: i64 = 9000000000000000000; var sum: i64 = 0;
        for r in 0..15 {{ let t = clock_ns(); for q in 0..{REPS} {{ {call} }} best = min(best, clock_ns() -% t); }}
        for z in 0..n {{ sum = sum *% 31 +% {seen}; }}
        print_i64(best); print(_, " "); print_i64(sum); newline();
    }}
    return 0;
}}
"""
def c(k, pc):
    e, e2, r, s0, _, body, *_ = L[k]; E, D = CT[e], CT[e2]; R = CT.get(r, "void"); m = "int32_t m = -1; " if k == "argmax" else ""
    bits = lambda x: f"({{ double q_ = {x}; uint64_t u_; memcpy(&u_, &q_, 8); u_; }})"
    val = bits("v") if r == "f64" else "(uint64_t)(int64_t)v"; seen = bits("d[z]") if e2[0] == "f" else "(uint64_t)(int64_t)d[z]"
    return f"""#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
#include <time.h>
#ifdef __clang__
#define NI __attribute__((noinline))
#else
#define NI __attribute__((noipa))
#endif
static int64_t now(void) {{ struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000LL + t.tv_nsec; }}
NI {R} kernel(int64_t n, const {E} *restrict a, const {D} *restrict b, {D} *restrict d, {E} k) {{ {f"{R} s = {s0}; " if r else ""}{m}for (int64_t i = 0; i < n; i++) {{ {body} }} {"return s;" if r else ""} }}
int main(void) {{ int64_t n = {N}; volatile {E} k = {pc}; {E} *a = malloc(n * sizeof *a); {D} *b = malloc(n * sizeof *b), *d = calloc(n, sizeof *d);
  uint64_t x = 88172645463325252ull; for (int64_t z = 0; z < n; z++) {{ x ^= x << 13; x ^= x >> 7; x ^= x << 17; a[z] = x % 100; b[z] = (x >> 32) % 100; }}
  int64_t best = INT64_MAX; uint64_t sum = 0;
  for (int r = 0; r < 15; r++) {{ int64_t t = now(); for (int q = 0; q < {REPS}; q++) {{ __asm__ volatile("" ::: "memory"); {f"{R} v = kernel(n, a, b, d, k); sum = (sum ^ {val}) + 1;" if r else "kernel(n, a, b, d, k);"} }} t = now() - t; if (t < best) best = t; }}
  for (int64_t z = 0; z < n; z++) sum = sum * 31 + {seen};
  printf("%ld %ld\\n", best, (int64_t)sum); }}
"""
def rust(k, pc):
    e, e2, r, s0, body, cb, *more = L[k]; fl = e[0] == "f"
    if more: b = more[0]
    else:
        b = cb.replace("a[i]", "*a").replace("b[i]", "*b").replace("d[i]", "*d").replace("0.0f", "0.0").replace("s > *b ? s : *b", "s.max(*b)")
        import re
        b = re.sub(r"if \((.*?)\) (?!\{)(.*?;)", r"if \1 { \2 }", b); b = re.sub(r"if \((.*?)\) \{", r"if \1 {", b); b = re.sub(r"else (?!\{)(.*?;)", r"else { \1 }", b)
        b = re.sub(r"s \+= \*(\w)", r"s = s.algebraic_add(*\1)" if r == "f64" else r"s += *\1 as i64", b)
    m = "let mut m = -1i32; " if k == "argmax" else ""; it = "for (i, ((a, b), d)) in a.iter().zip(b).zip(d.iter_mut()).enumerate()" if k == "argmax" else "for ((a, b), d) in a.iter().zip(b).zip(d.iter_mut())"; b = b.replace("s = i;", "s = i as i64;")
    return f"""#![allow(unused)] use std::hint::black_box; use std::time::Instant;
#[inline(never)] fn kernel(a: &[{e}], b: &[{e2}], d: &mut [{e2}], k: {e}) {f"-> {r}" if r else ""} {{ {f"let mut s: {r} = {s0};" if r else ""} {m}{it} {{ {b} }} {"s" if r else ""} }}
fn main() {{ let n = {N}usize; let mut a: Vec<{e}> = vec![]; let mut b: Vec<{e2}> = vec![]; let mut d: Vec<{e2}> = vec![0 as {e2}; n];
  let mut x = 88172645463325252u64; for _ in 0..n {{ x ^= x << 13; x ^= x >> 7; x ^= x << 17; a.push((x % 100) as {e}); b.push(((x >> 32) % 100) as {e2}); }}
  let mut best = u128::MAX; let mut sum = 0u64;
  for _ in 0..15 {{ let t = Instant::now(); for _ in 0..{REPS} {{ {f"let v = kernel(black_box(&a), black_box(&b), black_box(&mut d), black_box({pc} as {e})); sum = (sum ^ {'v.to_bits()' if r == 'f64' else 'v as i64 as u64'}).wrapping_add(1);" if r else f"kernel(black_box(&a), black_box(&b), black_box(&mut d), black_box({pc} as {e}));"} }} best = best.min(t.elapsed().as_nanos()); }}
  for z in &d {{ sum = sum.wrapping_mul(31).wrapping_add({'(*z as f64).to_bits()' if e2[0] == 'f' else '*z as i64 as u64'}); }}
  println!("{{best}} {{}}", sum as i64); }}
"""
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    res = {}; refs = [] if "no-refs" in opts else ["gcc", "clang", "rust"]
    for k in opts["only"].split(",") if "only" in opts else L:
        for pc in PC:
            names = [*who, *refs]; open(f"{d}/p.opt", "w").write(opt(k, pc))
            for n, p in who.items(): run([p, "build", f"{d}/p.opt", "-o", f"{d}/{n}"])
            if refs:
                open(f"{d}/p.c", "w").write(c(k, pc)); open(f"{d}/p.rs", "w").write(rust(k, pc))
                # As `+~` allows, and nothing more.
                free = ["-fassociative-math", "-fno-signed-zeros", "-fno-trapping-math"] if L[k][2] == "f64" else ["-fno-trapping-math", "-fno-math-errno"]
                for cc in ("gcc", "clang"): run([cc, "-O3", "-march=x86-64-v3", "-ffp-contract=off", *free, f"{d}/p.c", "-o", f"{d}/{cc}", "-lm"])
                run(["rustc", "-C", "opt-level=3", "-C", "target-cpu=x86-64-v3", "-C", "codegen-units=1", f"{d}/p.rs", "-o", f"{d}/rust"])
            ts = {n: [] for n in names}; sums = {}
            for r in range(rounds):
                for n in names[r % len(names):] + names[:r % len(names)]: x = run(["taskset", "-c", CPU, f"{d}/{n}"], capture_output=True, text=True).stdout.split(); ts[n].append(int(x[0]) / REPS); sums.setdefault(x[1], set()).add(n)
            assert len(sums) == 1, (k, pc, sums)
            q = {n: st.median(t) for n, t in ts.items()}
            res[f"{k}/{pc}"] = {"ns": q, "range": {n: [min(t), max(t)] for n, t in ts.items()}, "before_over_after": q[first] / q[new], **({"best_reference_over_after": min(q[n] for n in refs) / q[new]} if refs else {})}
            print(f"{k:13} {pc:3}% " + " ".join(f"{n} {v:7.1f}" for n, v in q.items()) + f"  before/after {q[first] / q[new]:6.2f}" + (f"  best reference/after {min(q[n] for n in refs) / q[new]:5.2f}" if refs else ""), flush=True)
json.dump({"rounds": rounds, "n": N, "results": res}, open(out, "w"), indent=1)
