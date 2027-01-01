import subprocess,time,glob,sys,statistics
B,N=sys.argv[1:3]; fs=sorted(glob.glob('bench/kernels/*.opt')+glob.glob('tests/run/*.opt'))
def t(c,f):
    a=time.perf_counter(); subprocess.run([c,'check',f],capture_output=True); return time.perf_counter()-a
R=[]
for f in fs:
    x=[];y=[]
    for _ in range(15): x.append(t(B,f)); y.append(t(N,f))
    R.append((min(y)/min(x),min(x)*1e3,min(y)*1e3,f))
R.sort(reverse=True)
for r in R[:6]: print('%.2f %.2f ms %.2f ms %s'%r)
print('geomean %.3f'%statistics.geometric_mean([r[0] for r in R]), len(R))
