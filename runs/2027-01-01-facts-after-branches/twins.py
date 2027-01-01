import subprocess,sys
src=open('tests/run/after_branches.opt').read()
T=[("result <= max(n, 0)","result <= max(n, 0) - 1"),("count = count + 1; }","count = count + 2; }"),("lo = mid + 1; } else { hi = mid; }","lo = mid + 1; } else { hi = mid - 1; }"),
("lo = mid + 1;","lo = mid + 2;"),("    if a > b { let t = a; a = b; b = t; }\n    prove","    prove"),("prove c >= x &&","prove c > x &&"),
("found = true; at = i;","found = true; at = i + 1;"),("found = true; at = i;","found = true; at = i - 1;"),("if found { return a[at]; }","if !found { return a[at]; }"),("var found: bool = false","var found: bool = true"),
("let inside = 0 <= i && i < n","let inside = 0 <= i || i < n"),("let inside = 0 <= i && i < n","let inside = 0 <= i && i <= n"),("if inside {","if !inside {"),
("if i < n { return a[i]; }","if i <= n { return a[i]; }"),("invariant 0 <= i { if a[i] == key { break; } i = i + 1; }","invariant 0 <= i { if a[i] == key { i = i - 1; break; } i = i + 1; }"),
("prove x <= 99 &&","prove x <= 98 &&"),("x <= 99 && x >= a","x <= b"),("x >= a;\n    return","x > a;\n    return"),
("let w = min(v, 30)","let w = min(v, 31)"),("prove !(x >= 7) || v >= 5","prove !(x >= 4) || v >= 5"),("max(w, 2)","max(w, 1)"),
("if x != 50 { d","if x != 51 { d"),("d = 1; }\n    return 100","d = 0; }\n    return 100"),("x > 100 { return 2; }","x > 100 { return 2; }\n prove x != 7;"),
("0 <= r && r < 100","0 < r && r < 100"),("r = y - x; } else if","r = x - y; } else if"),("y + 1 < h { row","y < h { row"),("if down && y","if down || y"),
("prove c >= x && c >= y && c >= z","prove (c == x && c >= y) || c == z")]
ok=0
for i,(a,b) in enumerate(T):
    if src.count(a)<1: print('stale',a); continue
    f='/tmp/optimal-probe-t.opt'; open(f,'w').write(src.replace(a,b,1))
    p=subprocess.run([sys.argv[1],'check',f],capture_output=True,text=True)
    if p.returncode==0: print('ACCEPTED',a,'->',b)
    else: ok+=1; 
    if i in (1,7,14,26) : print(p.stderr)
print(ok,len(T))
