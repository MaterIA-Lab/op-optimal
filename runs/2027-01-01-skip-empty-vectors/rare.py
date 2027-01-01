#!/usr/bin/env python3
"""Loops with much work behind a condition: before and after, against gcc, clang and Rust. The harness, its options
and the first two loops are those of ../2027-01-01-if-conversion/ifs.py. Usage: rare.py ROUNDS OUT.json old=COMPILER new=COMPILER [options]"""
import os
D = os.path.dirname(os.path.abspath(__file__)); head, tail = open(f"{D}/../2027-01-01-if-conversion/ifs.py").read().split("run = lambda"); exec(head)
L = {k: L[k] for k in ("heavy_i32", "heavy_f64")}
opts.setdefault("percent", "0,1,3,5,10,20,30,50,100"); PC = [int(x) for x in opts["percent"].split(",")]
# One step of the work, in Optimal, C and Rust, and how the steps are named.
def steps(n, o, c, r, ty):
    f = lambda t, kw: " ".join(f"{kw}x{j + 1} = {t.replace('{p}', f'x{j}')};" for j in range(n))
    return f(o, "let "), f(c, f"{ty} "), f(r, "let ")
MUL = lambda n: steps(n, "({p} *% 31) ^ ({p} >> 3)", "(int32_t)({p} * 31u) ^ ({p} >> 3)", "{p}.wrapping_mul(31) ^ ({p} >> 3)", "int32_t")
ADD = lambda n: steps(n, "({p} +% 77) ^ ({p} >> 3)", "(int32_t)({p} + 77u) ^ ({p} >> 3)", "{p}.wrapping_add(77) ^ ({p} >> 3)", "int32_t")
F32 = lambda n: steps(n, "{p} * 1.5 + 2.0", "{p} * 1.5f + 2.0f", "{p} * 1.5 + 2.0", "float")
U8 = lambda n: steps(n, "({p} +% 3) ^ 5", "(uint8_t)((uint8_t)({p} + 3) ^ 5)", "{p}.wrapping_add(3) ^ 5", "uint8_t")
o, c_, r = MUL(5)
L["two_conditions"] = ("i32", "i32", "", "", f"if a[i] < k && b[i] > 20 {{ let x0 = b[i]; {o} d[i] = x5; }}", f"if (a[i] < k && b[i] > 20) {{ int32_t x0 = b[i]; {c_} d[i] = x5; }}", f"if *a < k && *b > 20 {{ let x0 = *b; {r} *d = x5; }}")
L["sum_of_work"] = ("i32", "i32", "i64", "0", f"if a[i] < k {{ let x0 = b[i]; {o} s = s +% i64(x5); }}", f"if (a[i] < k) {{ int32_t x0 = b[i]; {c_} s += x5; }}", f"if *a < k {{ let x0 = *b; {r} s += x5 as i64; }}")
o, c_, r = ADD(8)
L["or_else_copy"] = ("i32", "i32", "", "", f"if a[i] < k {{ let x0 = b[i]; {o} d[i] = x8; }} else {{ d[i] = a[i]; }}", f"if (a[i] < k) {{ int32_t x0 = b[i]; {c_} d[i] = x8; }} else d[i] = a[i];", f"if *a < k {{ let x0 = *b; {r} *d = x8; }} else {{ *d = *a; }}")
L["count_and_work"] = ("i32", "i32", "i64", "0", f"if b[i] < 50 {{ s = s +% 1; }} if a[i] < k {{ let x0 = b[i]; {o} d[i] = x8; }}", f"if (b[i] < 50) s += 1; if (a[i] < k) {{ int32_t x0 = b[i]; {c_} d[i] = x8; }}", f"if *b < 50 {{ s += 1; }} if *a < k {{ let x0 = *b; {r} *d = x8; }}")
o, c_, r = F32(8)
L["chain_f32"] = ("f32", "f32", "", "", f"if a[i] < k {{ let x0 = b[i]; {o} d[i] = x8; }}", f"if (a[i] < k) {{ float x0 = b[i]; {c_} d[i] = x8; }}", f"if *a < k {{ let x0 = *b; {r} *d = x8; }}")
L["divide_f32"] = ("f32", "f32", "", "", "if a[i] < k { let x = b[i] / (b[i] + 2.0); d[i] = x / (x + 3.0); }", "if (a[i] < k) { float x = b[i] / (b[i] + 2.0f); d[i] = x / (x + 3.0f); }", "if *a < k { let x = *b / (*b + 2.0); *d = x / (x + 3.0); }")
o, c_, r = U8(24)
L["chain_u8"] = ("u8", "u8", "", "", f"if a[i] < k {{ let x0 = b[i]; {o} d[i] = x24; }}", f"if (a[i] < k) {{ uint8_t x0 = b[i]; {c_} d[i] = x24; }}", f"if *a < k {{ let x0 = *b; {r} *d = x24; }}")
exec("run = lambda" + tail)
