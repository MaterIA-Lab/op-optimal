#!/usr/bin/env python3
"""Loops that only compute one value, in several types and lengths: Optimal with its code at four places in
memory, against gcc, clang and Rust on the same loop. Every program must compute the same value.
Usage: probes.py ROUNDS OUT.json old=CHECKOUT new=CHECKOUT [--no-refs] [--only=NAME,...] [--lengths=N,...]
Lengths are read from memory, so no compiler sees them. C may reassociate the float loops, as `+~` does."""
import json, math, os, shutil, statistics as st, subprocess, sys, tempfile
args = [a for a in sys.argv[1:] if not a.startswith("--")]; opts = dict((a[2:].split("=", 1) + [""])[:2] for a in sys.argv[1:] if a.startswith("--"))
rounds, out = int(args[0]), args[1]; who = dict(a.split("=", 1) for a in args[2:]); first, *_, new = who
CPU = os.environ.get("CPU", str(max(os.sched_getaffinity(0)))); SHIFT = (0, 16, 32, 48)
LENGTHS = tuple(map(int, opts["lengths"].split(","))) if "lengths" in opts else (3, 8, 20, 37, 100, 1000, 30000, 1000000)
# name: element, result, start, Optimal, the same for compilers without `+~`, C, Rust
KINDS = {
    "sum_i32": ("i32", "i32", "0", "s = s +% a[i];", "", "s = (int32_t)((uint32_t)s + (uint32_t)a[i]);", "s = s.wrapping_add(*x);"),
    "sum_i32_to_i64": ("i32", "i64", "0", "s = s +% i64(a[i]);", "", "s += a[i];", "s = s.wrapping_add(*x as i64);"),
    "sum_u8_to_i64": ("u8", "i64", "0", "s = s +% i64(a[i]);", "", "s += a[i];", "s = s.wrapping_add(*x as i64);"),
    "dot_i16_to_i32": ("i16", "i32", "0", "s = s +% i32(a[i]) * i32(b[i]);", "", "s = (int32_t)((uint32_t)s + (uint32_t)(a[i] * b[i]));", "s = s.wrapping_add(*x as i32 * *y as i32);"),
    "dot_i32_to_i64": ("i32", "i64", "0", "s = s +% i64(a[i]) * i64(b[i]);", "", "s += (int64_t)a[i] * b[i];", "s = s.wrapping_add(*x as i64 * *y as i64);"),
    "max_i32": ("i32", "i32", "-1000000", "s = max(s, a[i]);", "", "s = s > a[i] ? s : a[i];", "s = s.max(*x);"),
    "count_i32": ("i32", "i64", "0", "s = s +% select(a[i] > b[i], 1, 0);", "", "s += a[i] > b[i];", "s += (*x > *y) as i64;"),
    "xor_u64": ("u64", "u64", "0", "s = s ^ a[i];", "", "s ^= a[i];", "s ^= *x;"),
    "sum_f64": ("f64", "f64", "0.0", "s = s +~ a[i];", "s = s + a[i];", "s += a[i];", "s = s.algebraic_add(*x);"),
    "dot_f64": ("f64", "f64", "0.0", "s = s +~ a[i] * b[i];", "s = s + a[i] * b[i];", "s += a[i] * b[i];", "s = s.algebraic_add(*x * *y);"),
    "sum_f32": ("f32", "f32", "0.0", "s = s +~ a[i];", "s = s + a[i];", "s += a[i];", "s = s.algebraic_add(*x);"),
}
CT = {"u8": "uint8_t", "i16": "int16_t", "i32": "int32_t", "i64": "int64_t", "u64": "uint64_t", "f64": "double", "f32": "float"}
def opt(k, m, reps, plain):
    e, r, s0, body, strict, *_ = KINDS[k]; body = strict if plain and strict else body; fl = e[0] == "f"
    fa, fb = ("%s(z %% 7)" % e, "%s(z %% 11 - 5)" % e) if e != "u8" else ("u8(z % 7)", "u8(z % 11)")
    if e == "u64": fb = "u64(z % 11)"
    s0 = f"-{r}({s0[1:]})" if s0[0] == "-" else f"{r}({s0})"
    seen = {"f64": "i64%(bits(v))", "f32": "i64%(bits(f64(v)))"}.get(r, "i64%(v)")
    return f"""fn kernel(n: i64, m: i64{{0..100000001}}, a: &[{e}; m], b: &[{e}; m]) -> {r} requires n <= m {{
    var s: {r} = {s0};
    for i in 0..n {{ {body} }}
    return s;
}}
fn main() -> i32 effects io, alloc {{
    region {{
        let m: i64 = {m}; let a = alloc [{e}; m]; let b = alloc [{e}; m]; let len = alloc [i64{{0..m + 1}}; 1]; len[0] = m;
        for z in 0..m {{ a[z] = {fa}; b[z] = {fb}; }}
        var best: i64 = 9000000000000000000; var sum: i64 = 0;
        for r in 0..15 {{ let t = clock_ns(); for q in 0..{reps} {{ let n = len[0]; let v = kernel(n, _, &a, &b); sum = (sum ^ {seen}) +% 1; }} best = min(best, clock_ns() -% t); }}
        print_i64(best); print(_, " "); print_i64(sum); newline();
    }}
    return 0;
}}
"""
def c(k, m, reps):
    e, r, s0, _, _, body, _ = KINDS[k]; E, R = CT[e], CT[r]; lo = "" if e in ("u8", "u64") else " - 5"
    return f"""#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __clang__
#define NI __attribute__((noinline))
#else
#define NI __attribute__((noipa))
#endif
static int64_t now(void) {{ struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000LL + t.tv_nsec; }}
NI {R} kernel(int64_t n, const {E} *restrict a, const {E} *restrict b) {{ {R} s = {s0}; for (int64_t i = 0; i < n; i++) {{ {body} }} return s; }}
int main(void) {{ volatile int64_t len = {m}; int64_t m = {m}; {E} *a = malloc(m * sizeof *a), *b = malloc(m * sizeof *b);
  for (int64_t z = 0; z < m; z++) {{ a[z] = z % 7; b[z] = z % 11{lo}; }}
  int64_t best = INT64_MAX; uint64_t sum = 0;
  for (int r = 0; r < 15; r++) {{ int64_t t = now(); for (int q = 0; q < {reps}; q++) {{ __asm__ volatile("" ::: "memory"); {R} v = kernel(len, a, b); uint64_t u; {"double d = v; memcpy(&u, &d, 8);" if r[0] == "f" else "u = (uint64_t)(int64_t)v;"} sum = (sum ^ u) + 1; }} t = now() - t; if (t < best) best = t; }}
  printf("%ld %ld\\n", best, (int64_t)sum); }}
"""
def rust(k, m, reps):
    e, r, s0, *_, body = KINDS[k]; lo = "" if e in ("u8", "u64") else " - 5"; two = "*y" in body
    return f"""use std::hint::black_box; use std::time::Instant;
#[inline(never)] fn kernel(a: &[{e}], b: &[{e}]) -> {r} {{ let mut s: {r} = {s0}; {"for (x, y) in a.iter().zip(b)" if two else "let _ = b; for x in a"} {{ {body} }} s }}
fn main() {{ let m = {m}i64; let a: Vec<{e}> = (0..m).map(|z| (z % 7) as {e}).collect(); let b: Vec<{e}> = (0..m).map(|z| (z % 11{lo}) as {e}).collect();
  let mut best = u128::MAX; let mut sum = 0u64;
  for _ in 0..15 {{ let t = Instant::now(); for _ in 0..{reps} {{ let n = black_box(m as usize); let v = kernel(black_box(&a[..n]), black_box(&b[..n])); sum = (sum ^ {"(v as f64).to_bits()" if r[0] == "f" else "v as i64 as u64"}).wrapping_add(1); }} best = best.min(t.elapsed().as_nanos()); }}
  println!("{{best}} {{}}", sum as i64); }}
"""
run = lambda c, **k: subprocess.run(c, check=True, **k)
with tempfile.TemporaryDirectory() as d:
    plain = {}
    for n, root in who.items():
        w = f"{d}/{n}"; shutil.copytree(f"{root}/compiler", f"{w}/compiler", ignore=shutil.ignore_patterns("target")); shutil.copytree(f"{root}/std", f"{w}/std"); p = f"{w}/compiler/src/x64.rs"; src = open(p).read(); pad = "a.gap(Fill::Align(16));"; assert src.count(pad) == 1
        plain[n] = "FAddR" not in open(f"{w}/compiler/src/sema.rs").read()
        for s in SHIFT: open(p, "w").write(src.replace(pad, f"a.gap(Fill::Align(64)); a.b(&[0xCC; {s}]);")); run(["cargo", "build", "--release", "-q"], cwd=f"{w}/compiler"); shutil.copy(f"{w}/compiler/target/release/optimal", f"{d}/cc-{n}{s}")
    res = {}; refs = [] if "no-refs" in opts else ["gcc", "clang", "rust"]
    for k in opts["only"].split(",") if "only" in opts else KINDS:
        for m in LENGTHS:
            reps = max(2, 400000 // (m + 20)); names = [f"{n}{s}" for s in SHIFT for n in who] + refs
            for n in who:
                f = f"{d}/p.opt"; open(f, "w").write(opt(k, m, reps, plain[n]))
                for s in SHIFT: run([f"{d}/cc-{n}{s}", "build", f, "-o", f"{d}/{n}{s}"])
            if refs:
                open(f"{d}/p.c", "w").write(c(k, m, reps)); open(f"{d}/p.rs", "w").write(rust(k, m, reps))
                free = ["-fassociative-math", "-fno-signed-zeros", "-fno-trapping-math"] if KINDS[k][0][0] == "f" else []
                for cc in ("gcc", "clang"): run([cc, "-O3", "-march=x86-64-v3", "-ffp-contract=off", *free, f"{d}/p.c", "-o", f"{d}/{cc}"])
                run(["rustc", "-C", "opt-level=3", "-C", "target-cpu=x86-64-v3", "-C", "codegen-units=1", f"{d}/p.rs", "-o", f"{d}/rust"])
            ts = {n: [] for n in names}; sums = set()
            for r in range(rounds):
                for n in names[r % len(names):] + names[:r % len(names)]: x = run(["taskset", "-c", CPU, f"{d}/{n}"], capture_output=True, text=True).stdout.split(); ts[n].append(int(x[0]) / reps); sums.add(x[1])
            assert len(sums) == 1, (k, m, sums)
            q = {n: st.mean(st.median(ts[f"{n}{s}"]) for s in SHIFT) for n in who} | {n: st.median(ts[n]) for n in refs}
            res[f"{k}/{m}"] = {"ns_per_call": q, "before_over_after": q[first] / q[new], **({"best_reference_over_after": min(q[n] for n in refs) / q[new]} if refs else {})}
            print(f"{k:15} {m:8} " + " ".join(f"{n} {v:10.1f}" for n, v in q.items()) + f"   before/after {q[first] / q[new]:6.2f}" + (f"   best reference/after {min(q[n] for n in refs) / q[new]:5.2f}" if refs else ""), flush=True)
json.dump({"rounds": rounds, "results": res}, open(out, "w"), indent=1)
