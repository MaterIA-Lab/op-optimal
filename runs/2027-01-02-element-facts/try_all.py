import sys,glob,json,subprocess,os
opt=sys.argv[1]; d=sys.argv[2]; ok=0
for f in sorted(glob.glob(d+"/*.opt")):
    want=open(f).readline().split("out:",1)[1].strip()
    c=subprocess.run([opt,"check",f,"--json"],capture_output=True,text=True); j=json.loads(c.stdout)
    if not j["ok"]:
        print("REJ",os.path.basename(f))
        for e in j["errors"]: print("    ",e["line"],e["code"],e["message"],"|",(e.get("notes") or [""])[0]); print("        >",open(f).read().split("\n")[e["line"]-1].strip())
        continue
    r=subprocess.run([opt,"run",f],capture_output=True,text=True,timeout=10); g=r.stdout.rstrip("\n")==want; ok+=g
    print("ok " if g else f"OUT got {r.stdout!r} want {want!r} {r.stderr[:100]}",os.path.basename(f))
print(ok)
