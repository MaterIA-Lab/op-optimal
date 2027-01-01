#!/usr/bin/env python3
"""Chains of k steps behind `if a[i] < percent`, for more frequencies than in the run on `if`, ns per 1,000 elements,
with OLD and NEW compilers. Also a pattern that the processor learns and that leaves no vector empty: one
element in every 4, 8 or 16. Usage, from the project root: break_even.py OLD NEW [--all] [--n=1000]. With 250,000
elements the processor cannot learn which of them need the work; with 1,000, over and over, it mostly does. Without --all, loops
that compile to the same bytes with both are left out."""
import os, subprocess, sys
D = os.path.dirname(os.path.abspath(__file__)); every = "--all" in sys.argv; old, new = [a for a in sys.argv[1:] if a[0] != "-"]
sys.argv = ["ifs.py", "1", "-", f"old={old}", f"new={new}", *[a for a in sys.argv if a[:4] == "--n="]]; exec(open(f"{D}/../2027-01-01-if-conversion/ifs.py").read().split("run = lambda")[0])
PC = [0, 1, 3, 5, 10, 20, 30, 50, 100, "1/4", "1/8", "1/16"]; worst = []
print(f"{'':36}" + "".join(f"{f'{p}%' if type(p) is int else p:>12}" for p in PC))
for e, step, ks in [("i32", "(x{p} *% 3) ^ (x{p} >> 3)", (1, 2, 3, 4, 6, 8, 12, 16)), ("i32", "(x{p} +% 3) ^ (x{p} >> 3)", (2, 4, 6, 8, 12, 16, 24)), ("f64", "x{p} * 1.5 + 2.0", (1, 2, 4, 6, 8, 12)), ("f32", "x{p} * 1.5 + 2.0", (2, 4, 8, 12)),
                    ("u8", "(x{p} +% 3) ^ 5", (4, 8, 16, 32, 48)), ("i16", "(x{p} *% 3) ^ (x{p} >> 3)", (4, 8, 12, 20)), ("i64", "(x{p} +% 3) ^ 5", (1, 2, 4, 8, 16)), ("f32", "x{p} / (x{p} + 2.0)", (1, 2, 3)), ("f64", "x{p} / (x{p} + 2.0)", (1, 2)), ("f64", "sqrt(x{p})", (1, 2, 3)), ("f32", "sqrt(x{p})", (1, 2, 3))]:
    for k in ks:
        L["t"] = (e, e, "", "", "if a[i] < k { let x0 = b[i]; " + " ".join(f"let x{j + 1} = {step.replace('{p}', str(j))};" for j in range(k)) + f" d[i] = x{k}; }}", ""); rows = []
        for pc in PC:
            text = opt("t", pc if type(pc) is int else 1)
            if type(pc) is str:
                at = text.index("a[z] = "); text = text[:at] + f"a[z] = select(z % {pc[2:]} == 1, {e}(0), {e}(99));" + text[text.index(";", at) + 1:]
            open("lab/g.opt", "w").write(text); r = []
            for n, cc in who.items(): subprocess.run([cc, "build", "lab/g.opt", "-o", f"lab/g-{n}"], check=True)
            if not every and open("lab/g-old", "rb").read() == open("lab/g-new", "rb").read(): break
            ts = {n: [] for n in who}
            for _ in range(7):
                for n in who: ts[n].append(int(subprocess.run(["taskset", "-c", CPU, f"lab/g-{n}"], capture_output=True, text=True).stdout.split()[0]) / REPS)
            a, b = (min(ts[n]) for n in who); a, b = a * 1000 / N, b * 1000 / N; rows.append(f"{a:6.0f}{b:6.0f}"); worst.append((a / b, f"{e} {step} k={k} {pc}"))
        if rows: print(f"{e:4}{step:28} k={k:2}{''.join(rows)}", flush=True)
print("worst before/after:"); [print(f"  {r:.2f}  {t}") for r, t in sorted(worst)[:12]]
