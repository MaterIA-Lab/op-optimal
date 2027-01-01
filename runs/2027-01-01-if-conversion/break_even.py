#!/usr/bin/env python3
"""Where computing both sides stops paying: chains of k steps behind `if a[i] < percent`, ns per 1,000 elements.
Usage, from the project root: break_even.py OLD NEW. A loop that NEW leaves alone takes as long as with OLD."""
import os, subprocess, sys
D = os.path.dirname(os.path.abspath(__file__)); old, new = sys.argv[1:3]
sys.argv = ["ifs.py", "1", "-", f"old={old}", f"new={new}"]; exec(open(f"{D}/ifs.py").read().split("run = lambda")[0])
worst = 9, ""
for e, step, ks in [("i32", "(x{p} *% 3) ^ (x{p} >> 3)", range(1, 9)), ("i32", "(x{p} +% 3) ^ (x{p} >> 3)", range(1, 12)), ("f64", "x{p} * 1.5 + 2.0", range(1, 9)), ("u8", "(x{p} +% 3) ^ 5", (1, 4, 8, 16, 32, 48)),
                    ("i16", "(x{p} *% 3) ^ (x{p} >> 3)", (1, 4, 8, 12, 16, 20)), ("i64", "(x{p} +% 3) ^ 5", range(1, 9)), ("f32", "x{p} / (x{p} + 2.0)", range(1, 4)), ("f64", "sqrt(x{p})", (1, 2))]:
    for k in ks:
        L["t"] = (e, e, "", "", "if a[i] < k { let x0 = b[i]; " + " ".join(f"let x{j + 1} = {step.replace('{p}', str(j))};" for j in range(k)) + f" d[i] = x{k}; }}", ""); text = ""
        for pc in (0, 1, 10, 50):
            r = []
            for cc in who.values():
                open("lab/g.opt", "w").write(opt("t", pc)); subprocess.run([cc, "build", "lab/g.opt", "-o", "lab/g"], check=True)
                r.append(min(int(subprocess.run(["taskset", "-c", CPU, "lab/g"], capture_output=True, text=True).stdout.split()[0]) / REPS for _ in range(7)))
            text += f"   {pc:2}%: {r[0]:6.0f} {r[1]:6.0f}"; worst = min(worst, (r[0] / r[1], f"{e} {step} k={k} {pc}%"))
        print(f"{e:4}{step:28} k={k:2}{text}", flush=True)
print("worst before/after:", worst)
