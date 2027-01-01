"""Break-even of the guarded work: chains of k steps behind `if a[i] < 1%`."""
import subprocess,sys
import re
exec(open('runs/2027-01-01-if-conversion/ifs.py').read().split("run = lambda")[0].replace('args = [a for a in sys.argv[1:] if not a.startswith("--")]','args=["3","x","old=lab/old-optimal","new=compiler/target/release/optimal"]').replace("for a in sys.argv[1:] if a.startswith","for a in [] if a.startswith"))
for e,step in [("i32","(x{p} *% 3) ^ (x{p} >> 3)"),("i32","(x{p} +% 3) ^ (x{p} >> 3)"),("f64","x{p} * 1.5 + 2.0"),("u8","(x{p} +% 3) ^ 5"),("f32","x{p} / (x{p} + 2.0)"),("f64","sqrt(x{p})")]:
  for k in (1,2,3,4,6,8,10,12,16,20):
    if "sqrt" in step or "/" in step:
        if k>6: continue
    body="if a[i] < k { let x0 = b[i]; "+" ".join(f"let x{j+1} = {step.replace('{p}',str(j))};" for j in range(k))+f" d[i] = x{k}; }}"
    L["t"]=(e,e,"","",body,"")
    r=[]
    for pc in (1,10):
        open("lab/g.opt","w").write(opt("t",pc))
        for c in ("lab/old-optimal","compiler/target/release/optimal"):
            subprocess.run([c,"build","lab/g.opt","-o","lab/g"],check=True)
            r.append(sorted(int(subprocess.run(["taskset","-c","1","lab/g"],capture_output=True,text=True).stdout.split()[0])/REPS for _ in range(5))[2])
    print(f"{e} {step:28} k={k:2}  1%: old {r[0]:6.0f} new {r[1]:6.0f}   10%: old {r[2]:6.0f} new {r[3]:6.0f}",flush=True)
