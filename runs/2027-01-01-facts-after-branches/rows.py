# programs of k independent ifs, and stress shapes
import sys,subprocess,time
opt=sys.argv[1]
def run(src,t=60):
    open('/tmp/optimal-probe-x.opt','w').write(src)
    a=time.time()
    try: p=subprocess.run([opt,'check','/tmp/optimal-probe-x.opt'],capture_output=True,text=True,timeout=t)
    except subprocess.TimeoutExpired: return 'timeout',t
    return ('proved' if p.returncode==0 else 'rejected'),time.time()-a
M="fn main() -> i32 { return 0; }\n"
for k in (1,2,4,6,8,10,12,16,24):
    c="fn f(n: i64{0..1000}, a: &[i32; n]) {\n var c: i64 = 0;\n for i in 0..n invariant 0 <= c && c <= %d * i {\n"%k
    for j in range(k): c+="  if a[i] > %d { c = c + 1; }\n"%j
    good=c+" }\n}\n"+M; bad=good.replace("<= %d * i"%k,"<= %d * i"%(k-1) if k>1 else "<= 0")
    s="fn f(x: i64, a: i64{0..100}) {\n var c: i64{0..100} = a;\n"+"".join("  if x > %d { c = %d; }\n"%(j,j) for j in range(k))+" prove c < 100;\n prove c != %d || x > 0;\n}\n"%50+M
    m="fn f(a: &[i64; 64]) {\n var m: i64 = a[0];\n"+"".join("  if a[%d] > m { m = a[%d]; }\n"%(j,j) for j in range(k))+" let z = a[0];\n}\n"+M
    l="fn f(%s) {\n var m: i64 = a0;\n"%", ".join("a%d: i64"%j for j in range(k+1))+"".join("  if a%d > m { m = a%d; }\n"%(j,j) for j in range(1,k+1))+" prove m >= a0;\n prove m >= a%d;\n}\n"%(k)+M
    print(k,*["%s %s %.3f |"%(n,*run(x)) for n,x in (("good",good),("bad",bad),("sets",s),("max",l))],flush=True)
