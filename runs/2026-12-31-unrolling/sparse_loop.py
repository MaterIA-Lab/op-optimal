import re,subprocess
s=open('clang.s').read(); a=s.index("spmv:"); b=s.index(".Lfunc_end3:")
head="spmv:\n\t.cfi_startproc\n"; tail="\n"
pro="\tpushq %rbx\n\tpushq %r12\n\tpushq %r13\n\tpushq %r14\n\tpushq %rbp\n\tpushq %r15\n\tmovq %rdi,%r15\n\tmovq %rsi,%r14\n\tmovq %rdx,%rbx\n\tmovq %rcx,%rbp\n\tmovq %r8,%r12\n\tmovq %r9,%r13\n\txorl %ecx,%ecx\n"
epi="\tpopq %r15\n\tpopq %rbp\n\tpopq %r14\n\tpopq %r13\n\tpopq %r12\n\tpopq %rbx\n\tret\n"
def one(k,acc="%xmm1"): return f"\tvmovsd {8*k}(%rbp,%r11,8),%xmm0\n\tmovslq {4*k}(%rbx,%r11,4),%rsi\n\tvmulsd (%r12,%rsi,8),%xmm0,%xmm0\n\tvaddsd %xmm0,%xmm1,%xmm1\n"
def fn(U,guard="set",carry=False,zero="split",bot="jmp"):
    o=pro
    if carry: o+="\tmovslq (%r14),%r8\n"
    o+="1:\n"+("\tmovq %r8,%r11\n" if carry else "\tmovslq (%r14,%rcx,4),%r11\n")+"\tleaq 1(%rcx),%rdi\n\tmovslq (%r14,%rdi,4),%r8\n\tcmpq %r8,%r11\n\tjge 7f\n"
    if U>1:
        o+=f"\tmovq %r8,%r9\n\tsubq ${U-1},%r9\n"
        if guard=="set": o+="\tcmpq %r8,%r9\n\tsetle %al\n\tmovzbl %al,%r10d\n\tcmpq %r9,%r11\n\tsetl %al\n\tmovzbl %al,%esi\n\tandq %rsi,%r10\n\ttestl %r10d,%r10d\n\tje 5f\n"
        else: o+="\tcmpq %r9,%r11\n\tjge 5f\n"
        o+="\tvxorps %xmm1,%xmm1,%xmm1\n2:\n"+"".join(one(k) for k in range(U))+f"\taddq ${U},%r11\n\tcmpq %r9,%r11\n\tjl 2b\n\tcmpq %r8,%r11\n\tjl 3f\n\tjmp 6f\n"
    o+="5:\tvxorps %xmm1,%xmm1,%xmm1\n3:\n"+one(0)+"\taddq $1,%r11\n\tcmpq %r8,%r11\n\tjl 3b\n\tjmp 6f\n7:\tvxorps %xmm1,%xmm1,%xmm1\n6:\tvmovsd %xmm1,0(%r13,%rcx,8)\n"
    o+="\tcmpq %r15,%rdi\n\tjge 8f\n\tmovq %rdi,%rcx\n\tjmp 1b\n8:\n"+epi
    return o
V={"roll":fn(1),"roll-carry":fn(1,carry=True),"u2":fn(2),"u4":fn(4),"u8":fn(8),"u8-g":fn(8,guard="one"),"u8-g-carry":fn(8,guard="one",carry=True),"u16-g-carry":fn(16,guard="one",carry=True),"u2-g-carry":fn(2,guard="one",carry=True)}
for n,f in V.items():
    open("t.s","w").write(s[:a]+head+f+tail+s[b:]); subprocess.run(["clang","t.s","-o","sv-"+n,"-lm"],check=True)
import statistics as st
N=["./clang"]+["./sv-"+n for n in V]; t={n:[] for n in N}; S=set()
for r in range(25):
    for n in N[r%len(N):]+N[:r%len(N)]: x=subprocess.run(["taskset","-c","1",n,"spmv"],capture_output=True,text=True).stdout.split(); t[n].append(int(x[0])/1e6); S.add(x[1])
print(len(S)); 
for n in N: print(f"{n:16} {st.median(t[n]):.4f}  min {min(t[n]):.4f}")
