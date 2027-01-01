import subprocess,time,sys
opt=sys.argv[1]; D='/tmp/optimal-probe-w.opt'
M="fn main() -> i32 { return 0; }\n"
def t(name,src):
    open(D,'w').write(src+M); a=time.time()
    try: p=subprocess.run([opt,'check',D,'--json'],capture_output=True,text=True,timeout=300); r='ok' if p.returncode==0 else p.stdout[:0]+'rejected'+(' gave-up' if 'given up' in p.stdout else '')
    except subprocess.TimeoutExpired: r='TIMEOUT'
    print(name,r,'%.2fs'%(time.time()-a),flush=True)
for k in (8,16,32,64):
    # each if sets one of several related variables from others
    b="".join(f"    if a[{j}] > x {{ x = y + {j}; y = z; }} else {{ z = x - {j}; }}\n" for j in range(k))
    t(f'tangle {k}',f"fn f(a: &[i64; 64]) effects trap {{\n    var x: i64 = a[1]; var y: i64 = a[2]; var z: i64 = a[3];\n{b}    let q = a[4];\n}}\n")
    b="".join(f"    if x > {j} && y > {j} {{ i = i + 1; }} else if y < {j} || x == {j} {{ i = 0; }}\n    s = s +% a[i];\n" for j in range(k))
    t(f'index {k}',f"fn f(n: i64, a: &[i64; n], x: i64, y: i64) -> i64 effects trap {{\n    var i: i64 = 0; var s: i64 = 0;\n{b}    return s;\n}}\n")
    b="".join(f"    s = s + min(max(a[{j}], -5), {j});\n" for j in range(k))
    t(f'minmax {k}',f"fn f(a: &[i64; 64]) -> i64 effects trap {{\n    var s: i64 = 0;\n{b}    return s;\n}}\n")
    b="".join(f"    let b{j} = x > {j} && y != {j}; if b{j} {{ c = c + 1; }}\n" for j in range(k))
    t(f'flags {k}',f"fn f(x: i64, y: i64) -> i64 {{\n    var c: i64 = 0;\n{b}    prove c <= {k} && c >= 0;\n    prove c < {k} || x > {k-1};\n return c; }}\n")
